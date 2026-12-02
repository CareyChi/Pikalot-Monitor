use super::{
    agent::{AgentHub, TaskCompletion},
    notify::{Message, MessageBody, Notifier},
};
use chrono::{DateTime, Local, Utc};
use croner::Cron;
use pikalot_core::{
    api_token::NodeAccess,
    storage::{Database, Result},
    task::{self, Execution, Target, Task, TaskChanges},
};
use pikalot_protocol::RunTask;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Mutex as AsyncMutex, task::JoinHandle};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const RESULT_TIMEOUT: Duration = Duration::from_secs(7260);

struct Inner {
    database: Arc<Database>,
    hub: AgentHub,
    notifier: Notifier,
    changes: TaskChanges,
    stop: CancellationToken,
    jobs: TaskTracker,
    accepting: Mutex<bool>,
    last_sequence: AsyncMutex<HashMap<i64, u64>>,
}

#[derive(Clone)]
pub(super) struct TaskRunner(Arc<Inner>);

struct Schedule {
    expression: String,
    cron: Cron,
    next: Option<i64>,
}
fn next(cron: &Cron, now: i64) -> Option<i64> {
    let local = DateTime::<Utc>::from_timestamp_millis(now)?.with_timezone(&Local);
    cron.find_next_occurrence(&local, false)
        .ok()
        .map(|time| time.timestamp_millis())
}
fn schedules(
    tasks: &[Task],
    previous: &mut BTreeMap<i64, Schedule>,
    now: i64,
) -> BTreeMap<i64, Schedule> {
    tasks
        .iter()
        .filter(|task| task.config.kind == "cron")
        .filter_map(|task| {
            let expression = task.config.schedule.as_ref()?;
            if let Some(old) = previous.remove(&task.id) {
                if old.expression == *expression {
                    return Some((task.id, old));
                }
            }
            let cron = task::parse_cron(expression).ok()?;
            let next = next(&cron, now);
            Some((
                task.id,
                Schedule {
                    expression: expression.clone(),
                    cron,
                    next,
                },
            ))
        })
        .collect()
}
fn due(schedules: &mut BTreeMap<i64, Schedule>, now: i64) -> Vec<i64> {
    schedules
        .iter_mut()
        .filter_map(|(&id, schedule)| {
            if schedule.next.is_some_and(|at| at <= now) {
                schedule.next = next(&schedule.cron, now);
                Some(id)
            } else {
                None
            }
        })
        .collect()
}

impl TaskRunner {
    pub(super) async fn start(
        database: Arc<Database>,
        hub: AgentHub,
        notifier: Notifier,
        stop: CancellationToken,
    ) -> Result<(Self, JoinHandle<()>)> {
        let tasks = task::list(&database, NodeAccess::All).await?;
        let schedule = schedules(&tasks, &mut BTreeMap::new(), hub.now_ms());
        let runner = Self(Arc::new(Inner {
            database,
            hub,
            notifier,
            stop,
            changes: TaskChanges::default(),
            jobs: TaskTracker::new(),
            accepting: Mutex::new(true),
            last_sequence: AsyncMutex::new(HashMap::new()),
        }));
        let worker = tokio::spawn(runner.clone().run_schedule(schedule));
        Ok((runner, worker))
    }

    pub(super) fn changes(&self) -> &TaskChanges {
        &self.0.changes
    }

    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) -> bool {
        let accepting = self.0.accepting.lock().unwrap();
        if !*accepting || self.0.stop.is_cancelled() {
            return false;
        }
        self.0.jobs.spawn(future);
        true
    }

    pub(super) async fn run_manually(&self, id: i64, access: NodeAccess) -> Result<()> {
        let execution = task::execution(&self.0.database, id, access, None, true).await?;
        self.dispatch(execution);
        Ok(())
    }

    pub(super) fn trigger(&self, mut ids: Vec<i64>, alert_node: i64) {
        ids.sort_unstable();
        ids.dedup();
        let runner = self.clone();
        self.spawn(async move {
            for id in ids {
                if runner.0.stop.is_cancelled() {
                    break;
                }
                runner.load_and_dispatch(id, Some(alert_node)).await;
            }
        });
    }

    async fn load_and_dispatch(&self, id: i64, alert_node: Option<i64>) {
        match task::execution(&self.0.database, id, NodeAccess::All, alert_node, false).await {
            Ok(execution) => self.dispatch(execution),
            Err(error) if error.is::<task::TaskError>() => (),
            Err(_) => tracing::warn!(task_id = id, "读取任务执行范围失败"),
        }
    }

    fn dispatch(&self, execution: Execution) {
        let task = Arc::new(execution.task);
        for target in execution.targets {
            let runner = self.clone();
            let task = task.clone();
            self.spawn(async move {
                match runner
                    .exec(target.id, task.config.command.clone(), &runner.0.stop)
                    .await
                {
                    Ok(Some(completion)) => runner.record(&task, target, completion).await,
                    Ok(None) => (),
                    Err(_) => tracing::warn!(
                        task_id = task.id,
                        node_id = target.id,
                        "分配任务执行编号失败"
                    ),
                }
            });
        }
    }

    pub(super) async fn exec(
        &self,
        node: i64,
        command: String,
        cancelled: &CancellationToken,
    ) -> Result<Option<TaskCompletion>> {
        if self.0.stop.is_cancelled() || cancelled.is_cancelled() {
            return Ok(None);
        }
        let run_id = task::allocate_run_id(&self.0.database, self.0.hub.now_ms()).await?;
        Ok(tokio::select! {
            biased;
            () = self.0.stop.cancelled() => None,
            completion = self.0.hub.execute_task(node, RunTask { run_id, command }, cancelled, RESULT_TIMEOUT) => completion,
        })
    }

    async fn record(&self, task: &Task, target: Target, completion: TaskCompletion) {
        let (success, output, error) = match completion.result {
            Ok(result) => (
                result.success,
                String::from_utf8_lossy(&result.output).into_owned(),
                result.error,
            ),
            Err(error) => (false, String::new(), Some(error.to_string())),
        };
        {
            let mut sequence = self.0.last_sequence.lock().await;
            if sequence
                .get(&task.id)
                .is_none_or(|&value| value < completion.sequence)
            {
                match task::record_result(
                    &self.0.database,
                    task.id,
                    completion.dispatched_at,
                    success,
                )
                .await
                {
                    Ok(true) => {
                        sequence.insert(task.id, completion.sequence);
                    }
                    Ok(false) => {
                        sequence.remove(&task.id);
                    }
                    Err(_) => tracing::warn!(task_id = task.id, "保存任务结果失败"),
                }
            }
        }
        if !success || task.config.notify_success {
            let node = self
                .0
                .notifier
                .capture_node(target.id)
                .await
                .unwrap_or_else(|_| {
                    tracing::warn!(node_id = target.id, "读取任务通知节点失败");
                    None
                });
            self.0.notifier.enqueue(
                task.config.notification_group_id,
                Message {
                    body: MessageBody::Task {
                        task: task.config.name.clone(),
                        node: target.name,
                        success,
                        output,
                        error,
                    },
                    node,
                },
            );
        }
    }

    async fn run_schedule(self, mut schedule: BTreeMap<i64, Schedule>) {
        loop {
            let now = self.0.hub.now_ms();
            let delay = schedule
                .values()
                .filter_map(|entry| entry.next)
                .min()
                .map_or(60_000, |at| (at - now).clamp(0, 60_000));
            tokio::select! {
                biased;
                () = self.0.stop.cancelled() => break,
                () = self.0.changes.notified() => {
                    match task::list(&self.0.database, NodeAccess::All).await {
                        Ok(tasks) => {
                            schedule = schedules(&tasks, &mut schedule, self.0.hub.now_ms());
                            let ids: HashSet<_> = tasks.iter().map(|task| task.id).collect();
                            self.0.last_sequence.lock().await.retain(|id, _| ids.contains(id));
                        }
                        Err(_) => tracing::warn!("重新加载任务调度失败"),
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(delay as u64)) => {
                    for id in due(&mut schedule, self.0.hub.now_ms()) {
                        if self.0.stop.is_cancelled() { break; }
                        self.load_and_dispatch(id, None).await;
                    }
                }
            }
        }
    }

    pub(super) async fn shutdown(&self) {
        *self.0.accepting.lock().unwrap() = false;
        self.0.stop.cancel();
        self.0.jobs.close();
        self.0.jobs.wait().await;
    }
}

#[cfg(test)]
mod tests;
