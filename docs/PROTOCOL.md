宿主与插件通过 `crates/proto` 的 stdio 有界帧通信；运行时接口在 `crates/sdk`；适配器契约 schema 与 fixtures 在 `contracts/satori-link/v1`。协议结构、配置校验与 manifest 类型均以 Rust 定义为准。
