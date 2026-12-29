插件仅承载业务功能，通过 SDK 调宿主服务；禁止依赖 adapter、axum、tokio-tungstenite、libsqlite3-sys，禁止读取 platform_extension。根工作区默认只构建宿主。
