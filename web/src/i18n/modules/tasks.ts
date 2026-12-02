import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('tasks', {
  'zh-CN': {
    title: '任务', create: '创建任务', edit: '编辑任务', delete: '删除任务',
    run: '手动执行', submitted: '已提交执行', confirm: '确认',
    alertNodeRun: '触发警报的节点执行时不支持手动执行',
    fields: { name: '名称', type: '类型', schedule: 'Cron 表达式', command: '命令', cover: '覆盖范围', servers: '特定服务器', notificationGroup: '通知组', notifySuccess: '推送成功的通知' },
    columns: { notifySuccess: '发送成功通知', lastRun: '最后执行', result: '结果' },
    types: { cron: '计划任务', trigger: '触发任务' },
    covers: { include: '仅特定服务器', exclude: '排除特定服务器', alert_node: '触发警报的节点' },
    results: { success: '成功', failure: '失败' },
    validation: { name: '请输入名称', command: '请输入命令', schedule: '请输入含秒的六段 Cron 表达式', cover: '计划任务不能使用触发警报的节点' },
  },
  en: {
    title: 'Tasks', create: 'Create task', edit: 'Edit task', delete: 'Delete tasks',
    run: 'Run now', submitted: 'Execution submitted', confirm: 'Confirm',
    alertNodeRun: 'Alert-node tasks cannot be run manually',
    fields: { name: 'Name', type: 'Type', schedule: 'Cron expression', command: 'Command', cover: 'Scope', servers: 'Specific servers', notificationGroup: 'Notification group', notifySuccess: 'Notify on success' },
    columns: { notifySuccess: 'Success notification', lastRun: 'Last run', result: 'Result' },
    types: { cron: 'Scheduled task', trigger: 'Triggered task' },
    covers: { include: 'Only specific servers', exclude: 'Except specific servers', alert_node: 'Alerting server' },
    results: { success: 'Success', failure: 'Failure' },
    validation: { name: 'Enter a name', command: 'Enter a command', schedule: 'Enter a six-field Cron expression including seconds', cover: 'Scheduled tasks cannot use the alerting server' },
  },
})
