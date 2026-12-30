//! Remote source infrastructure. The offline reader is only used in interoperability tests.

mod config;
mod cover;
pub mod crawler;
pub mod epub_builder;
mod http;
pub mod legado;
pub mod opds;
mod parse;
mod policy;
pub mod rss;
pub mod rule_engine;
mod vault;
pub mod webdav;

pub use config::{CredentialChange, SourceConfig, SourceCredentials, SourceKind, SourceRegistry};
pub use cover::{Cover, MAX_COVER_BYTES};
pub use http::{SourceClient, SourceSession, MAX_PAGE_BYTES};
pub use parse::bounded as run_source_work;
pub use policy::AddressPolicy;
pub use tokio_util::sync::CancellationToken;

pub type Result<T> = std::result::Result<T, SourceError>;

// Keep errors safe for IPC. Never embed URLs, headers, server bodies, or serde errors.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("书源配置无效，地址仅支持不含账号、查询参数和片段的 HTTP(S) 地址")]
    InvalidConfig,
    #[error("未找到书源")]
    NotFound,
    #[error("书源文件不可读或写入失败，未覆盖损坏的数据")]
    Storage,
    #[error("凭据格式无效或无法通过安全连接发送")]
    Credentials,
    #[error("设备凭据保护不可用，请检查系统密钥或改用仅本次使用")]
    Vault,
    #[error("系统密钥已失效或凭据损坏，请编辑此书库并重新登录")]
    VaultInvalid,
    #[error("更换地址或书源类型前，请明确选择清除凭据或重新登录")]
    EndpointChanged,
    #[error("旧凭据迁移或清理未完成，旧文件已保留。仍可编辑书库，请检查设备密钥和目录权限，或重新登录。")]
    Migration,
    #[error("该书源不允许访问此地址")]
    Blocked,
    #[error("书源地址解析失败")]
    Resolve,
    #[error("书源连接失败")]
    Network,
    #[error("书源返回 HTTP {0}")]
    Status(u16),
    #[error("重定向无效或次数过多")]
    Redirect,
    #[error("响应超过大小限制")]
    TooLarge,
    #[error("请求超时")]
    Timeout,
    #[error("操作已取消")]
    Cancelled,
    #[error("封面不是支持的光栅图像")]
    InvalidCover,
    #[error("电子书内容无效或超过生成配额")]
    InvalidBook,
    #[error("未识别到有效的 OPDS 目录，或目录内容超过限制")]
    InvalidCatalog,
    #[error("此书源需要可选脚本功能，当前版本未启用")]
    ScriptDisabled,
    #[error("规则字段无效、选择器不匹配或结果超过配额")]
    Rule,
    #[error("此书库未提供可用的关键字搜索")]
    Search,
    #[error("下载文件写入失败，请检查可用空间")]
    Download,
}

pub use opds::{SourceItem, SourcePage};

/// Protocol adapters receive a policy-bound session, never the credential store.
pub trait SourceProvider: Send + Sync {
    fn kind(&self) -> SourceKind;
    fn browse(
        &self,
        session: &SourceSession,
        page: Option<&str>,
        cancel: &CancellationToken,
    ) -> impl std::future::Future<Output = Result<SourcePage>> + Send;
}
