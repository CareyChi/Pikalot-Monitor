pub trait MonitoringReader {
    type Error;

    fn nodes(&self) -> Result<Vec<Node>, Self::Error>;
    fn targets(&self) -> Result<Vec<MonitoringTarget>, Self::Error>;
    fn operator_targets(
        &self,
        node_id: i64,
    ) -> Result<std::collections::BTreeMap<String, Vec<i64>>, Self::Error>;

    /// 按节点查询 UTC 毫秒时间窗 [from_ms, to_ms)。
    fn history(
        &self,
        node_id: i64,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<MonitoringSample>, Self::Error>;
}

pub struct Node {
    pub id: i64,
}

pub struct MonitoringTarget {
    pub id: i64,
    pub name: String,
}

pub struct MonitoringSample {
    pub ts: i64,
    pub service_id: i64,
    pub latency_ms: Option<f64>,
    pub packet_loss: Option<f64>,
}

pub struct TrafficSample {
    pub node_id: i64,
    pub received_at_ms: i64,
    pub boot_time: u64,
    pub net_down_total: u64,
    pub net_up_total: u64,
}

pub struct NodeDeleted(pub i64);

pub struct MonitoringServiceDeleted(pub i64);
