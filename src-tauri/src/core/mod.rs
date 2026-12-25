//! Núcleo de la aplicación, **sin** dependencia de la ventana de Tauri: toda la lógica de los
//! comandos vive aquí y se prueba con git real y un `Prompter` falso.

pub mod ai;
pub mod api;
mod app;
mod auth_ops;
mod branch_ops;
mod clone_ops;
mod commands;
pub mod error;
pub mod external;
mod history_ops;
pub mod menu;
mod merge_ops;
mod pr_conflicts;
mod pr_ops;
mod pr_review_ops;
pub mod pr_review_store;
pub mod prompter;
pub mod refs_ops;
mod remote_ops;
pub mod session_file;
pub mod settings;
mod tag_ops;
pub mod watch;

#[cfg(test)]
mod tests;

pub use ai::{AiSettingsLoad, AiStore, StoredAi};
pub use api::{
    AiAccounts, AiAccountsRequest, AiCommitOptions, AiCommitReport, AiCommitSuggestion,
    AiConflictSuggestion, AiContextPreview, AiEndpointTest, AiExcludeReason, AiExcludedFile,
    AiLoginInfo, AiLoginRequest, AiPrConflictOptions, AiPreviewFile, AiProfileInfo,
    AiProviderState, AiPullRequestOptions, AiPullRequestSuggestion, AiReviewBuild,
    AiReviewCategory, AiReviewChangeKind, AiReviewCheckVerdict, AiReviewComment, AiReviewEvent,
    AiReviewEventKind, AiReviewFileWalkthrough, AiReviewIntentMatch, AiReviewLocalCheck,
    AiReviewMissingTest, AiReviewOptions, AiReviewPhase, AiReviewReport, AiReviewRisk,
    AiReviewSeverity, AiReviewSide, AiReviewStats, AiReviewSuggestion, AiReviewSynthesis,
    AiReviewVerdict, AiReviewWalkthroughGroup, AiReviewWalkthroughStatus, AiRunSelection,
    AiSettingsPatch, AiState, AmendDraft, ApiSessionEvent, ApiSessionEventKind, ApiSnapshot,
    AppEvent, AppState, CloneProgressEvent, Closed, CommitResult, CredentialTest, Done, EventSink,
    GitInfo, HunkArg, ModelPatch, NoticeEvent, OpenResult, PrConflictApplied, PrConflictFile,
    PrConflictOption, PrConflictResolution, PrConflicts, SavedReport, SnapshotEvent, TabInfo,
};
pub use app::{default_data_dir, locate_git, AppConfig, AppCore, CLOSE_GRACE, SOFT_TAB_LIMIT};
pub use auth_ops::{
    AuthOptions, CliAuthStatus, DeviceLoginPoll, DeviceLoginStart, OAuthAvailability,
};
pub use branch_ops::{PushBranchResult, RebaseOutcome};
pub use clone_ops::{CloneAuthArg, CloneMethod};
pub use error::{ApiError, ApiResult};
pub use external::{validate_external_url, validate_remote_web_url};
pub use merge_ops::{
    ConflictResolution, ConflictSummary, ContinueResult, HunkChoice, HunkSide, MergeStartResult,
    MergeState,
};
pub use pr_ops::{
    CommentInput, PrAction, PrCheckout, PrDiff, PrOmitted, PrProviderFactory, PrReviewExtras,
    PrSupport,
};
pub use pr_review_store::{PrReviewStore, StoredReport, STORED_REPORT_FORMAT};
pub use prompter::Prompter;
pub use refs_ops::ExtraRefs;
pub use remote_ops::{RemoteView, WebTarget};
pub use session_file::{SavedTab, SessionData, SessionLoad, SessionStore};
pub use settings::{
    AboutInfo, CliStatus, GitDetect, GitIdentity, ProfileRule, Settings, SettingsLoadInfo,
    SettingsLoadStatus, SettingsStore, SettingsView, Theme,
};
