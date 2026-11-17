//! rgx-drive — 控制器驱动层（B3 / M6，P1 起交付）。
//!
//! 面向虚拟控制器（ROBOGUIDE workcell 的 services.txt 端口族）与真机的
//! 协议客户端，兼作 golden oracle 适配层（驱动 tp_sm / Profiler 出对拍数据）。
//! 传输目标一律用 [`Endpoint`] 描述，端口从 workcell 的 services.txt 解析，
//! 不做硬编码（同工位不同实例端口不同）。

/// 传输协议族。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// 控制器内置 Web 服务器协议（CGTP）。
    Cgtp,
    /// HTTP KCL 逃生通道。
    HttpKcl,
    /// Telnet KCL。
    TelnetKcl,
    /// FTP 文件传输。
    Ftp,
}

/// 连接端点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub protocol: Protocol,
}

pub mod golden;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_roundtrips_debug() {
        let ep = Endpoint {
            host: "127.0.0.1".to_string(),
            port: 8080,
            protocol: Protocol::HttpKcl,
        };
        assert!(format!("{ep:?}").contains("HttpKcl"));
    }
}
