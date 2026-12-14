use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[cfg(test)]
    #[error(transparent)]
    Intent(#[from] crate::intent::Failure),
    #[error("{0}")]
    RetainedInput(String),
    #[error("{0}")]
    RetainedPublicationUnsupported(String),
    #[error("{0}")]
    RetainedHistoryBlocked(String),
    #[error("{0}")]
    RetainedStaleBasis(String),
    #[error("{0}")]
    RetainedOwnership(String),

    #[error("prime --summary requires JSON; use tasks --json prime --summary")]
    SummaryRequiresJson,
    #[error(
        "prime summary exceeds 12288 bytes with required metadata; rerun the same JSON prime without --summary and capture stdout to a file"
    )]
    SummaryTooLarge,
    #[error("show --summary requires JSON; use tasks --json show ID --summary")]
    ShowSummaryRequiresJson,
    /// A pretty-only display switch under resolved JSON output.
    #[error("{0}")]
    RequiresPretty(String),
    #[error(
        "show summary exceeds 12288 bytes with required detail; rerun the same JSON show without --summary and capture stdout to a file"
    )]
    ShowSummaryTooLarge,
    #[error("no tasks/.config.toml found above {0}")]
    NoProject(PathBuf),
    #[error("no tasks/.config.toml found above {dir}; {next}")]
    NoProjectNext { dir: PathBuf, next: String },
    #[error("{0}")]
    Config(String),
    #[error("Records are on Titan. Start the project session there.")]
    RecordsOnTitan,
    #[error("{0}")]
    IdentityInvalid(String),
    #[error("{0}")]
    IdentityPrefixMismatch(String),
    #[error("{0}")]
    IdentityCommitted(String),
    #[error("{0}")]
    RootDetached(String),
    #[error("task {0} not found")]
    TaskNotFound(String),
    /// `task_not_found` with what to do next, after the fact rather than inside it.
    #[error("task {id} not found; {next}")]
    TaskNotFoundNext { id: String, next: String },
    #[error("cannot resolve {0}")]
    UnresolvableId(String),
    #[error("invalid id {0:?}: {1}")]
    InvalidId(String, String),
    #[error("{file}: {detail}")]
    Parse { file: String, detail: String },
    #[error(
        "{id} ({path}) uses unsupported record format {format}; upgrade tasks to read or modify it"
    )]
    UnsupportedRecordVersion {
        id: String,
        path: String,
        format: u32,
    },
    #[error("{0}")]
    DecisionConflict(String),
    #[error("{0}")]
    DecisionHeld(String),
    #[error("{0}")]
    StaleScope(String),
    #[error("{0}")]
    DecisionNotFound(String),
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    ReservedTag(String),
    #[error("{0}")]
    ReservedNote(String),
    #[error("{0}")]
    TitleTooLong(String),
    #[error("task {0} changed since it was read; refresh with tasks show --json")]
    TaskRevisionMismatch(String),
    #[error(
        "direct children of task {0} changed since they were read; refresh with tasks show --json"
    )]
    TaskChildrenRevisionMismatch(String),
    #[error(
        "task {0} has no matching direct parent in this project; refresh with tasks show --json"
    )]
    TaskParentRevisionMismatch(String),
    #[error("{0}")]
    ClaimFenceRefused(String),
    #[error("{0} has open dependencies: {1}")]
    OpenDependencies(String, String),
    #[error("{0} has open descendants: {1}")]
    OpenDescendants(String, String),
    #[error("{0} has open goal members: {1}")]
    OpenGoalMembers(String, String),
    #[error("{0} has unresolved goal members: {1}")]
    UnresolvedGoalMembers(String, String),
    #[error("{0} has decayed goal members: {1}")]
    DecayedGoalMembers(String, String),
    #[error("{0} has a membership cycle: {1}")]
    GoalMembershipCycle(String, String),
    #[error("invalid transition {0} -> {1}")]
    InvalidTransition(String, String),
    #[error("dependency cycle: {0}")]
    Cycle(String),
    #[error("{0}")]
    Ambiguous(String),
    #[error("{0}")]
    DocNotFound(String),
    #[error("{0}")]
    SpecialFile(String),
    #[error("{detail}")]
    Reference { kind: &'static str, detail: String },
    #[error("{0}")]
    RefNotFound(String),
    #[error("{0}")]
    RefOutputMissing(String),
    #[error("{0}")]
    RefCitesAttachment(String),
    #[error("{0}")]
    RefNotText(String),
    #[error("{0} changed on disk; {1}")]
    ConcurrentModification(String, String),
    #[error("{0} is claimed by {1}")]
    Claimed(String, String),
    #[error("{0}")]
    StaleCopy(String),
    #[error("{0}")]
    Moved(String),
    #[error("{0}")]
    MovePending(String),
    #[error("{0}")]
    RetiredProject(String),
    #[error("{0}")]
    OpenTasks(String),
    #[error("{0}")]
    UnreadableCheckout(String),
    /// The start path a command opens from (`-C`, the current directory, or `where PATH`)
    /// does not exist: removed, a dangling symlink, or a deleted current directory.
    #[error("{0}")]
    CheckoutMissing(String),
    /// Git rejected a worktree whose `.git` file points at a target that does not exist:
    /// its admin directory was pruned, or its main repository moved or was deleted.
    #[error("{0}")]
    WorktreeOrphaned(String),
    #[error("{0}")]
    NotRegisteredCheckout(String),
    #[error("{0}")]
    CheckoutConflict(String),
    #[error("{0}")]
    RecordsMoved(String),
    #[error("{0}")]
    RecordsUnpaired(String),
    #[error("{0}")]
    RecordsInTree(String),
    #[error("{0}")]
    Halted(String),
    #[error("{0}")]
    ParkInvalidated(String),
    #[error("{0}")]
    NestedLane(String),
    #[error("{0}")]
    NeedHeld(String),
    #[error("{0}")]
    UnknownNeed(String),
    #[error("{0}")]
    UnknownGroup(String),
    #[error("{0}")]
    Editor(String),
    #[error("{0}")]
    InvalidAttachmentName(String),
    #[error("{0}")]
    AttachmentExists(String),
    #[error("{0}")]
    AttachmentMissing(String),
    #[error("{0}")]
    AttachmentUnsafe(String),
    #[error("{0}")]
    AttachmentTooLarge(String),
    #[error("{0}")]
    ClipboardUnavailable(String),
    #[error("{0}")]
    MultipartUncuttable(String),
    #[error("{0}")]
    MultipartTooLarge(String),
    #[error("{0}")]
    MultipartValidatorsUndeclared(String),
    #[error("{0}")]
    MultipartMember(String),
    #[error("{0}")]
    MultipartRemovalUnpublished(String),
    #[error("{0}")]
    MultipartNotText(String),
    #[error("{0}")]
    MultipartInvalidContent(String),
    #[error("{0}")]
    ClipboardNoImage(String),
    #[error("{0}")]
    ArchiveUnverified(String),
    #[error("{0}")]
    StagedSnapshot(String),
    #[error("io: {0}")]
    Io(String),
    /// Git discovery stopped at a `.git` that is an empty directory, which git itself
    /// takes for absent; reported as `io` like any other unreadable marker.
    #[error("io: {detail}")]
    EmptyGitMarker { marker: PathBuf, detail: String },
    /// No `tasks/.config.toml` above `dir`, and git discovery stopped at an empty `.git`
    /// directory: full-id commands route through the registry, everything else fails `io`.
    #[error("io: {detail}")]
    NoProjectEmptyGit {
        dir: PathBuf,
        marker: PathBuf,
        detail: String,
    },
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Io(e.to_string())
    }
}

impl Error {
    /// Appends `suffix` to the human-readable detail; the kind is unchanged.
    pub fn with_suffix(self, suffix: &str) -> Error {
        match self {
            #[cfg(test)]
            error @ Error::Intent(_) => error,
            Error::NoProjectNext { dir, next } => Error::NoProjectNext {
                dir,
                next: next + suffix,
            },
            Error::Config(detail) => Error::Config(detail + suffix),
            Error::IdentityInvalid(detail) => Error::IdentityInvalid(detail + suffix),
            Error::IdentityPrefixMismatch(detail) => Error::IdentityPrefixMismatch(detail + suffix),
            Error::IdentityCommitted(detail) => Error::IdentityCommitted(detail + suffix),
            Error::RootDetached(detail) => Error::RootDetached(detail + suffix),
            Error::TaskNotFound(detail) => Error::TaskNotFound(detail + suffix),
            Error::TaskNotFoundNext { id, next } => Error::TaskNotFoundNext {
                id,
                next: next + suffix,
            },
            Error::UnresolvableId(detail) => Error::UnresolvableId(detail + suffix),
            Error::InvalidId(id, detail) => Error::InvalidId(id, detail + suffix),
            Error::Parse { file, detail } => Error::Parse {
                file,
                detail: detail + suffix,
            },
            Error::UnsupportedRecordVersion { id, path, format } => {
                Error::UnsupportedRecordVersion {
                    id,
                    path: path + suffix,
                    format,
                }
            }
            Error::DecisionConflict(detail) => Error::DecisionConflict(detail + suffix),
            Error::DecisionHeld(detail) => Error::DecisionHeld(detail + suffix),
            Error::StaleScope(detail) => Error::StaleScope(detail + suffix),
            Error::DecisionNotFound(detail) => Error::DecisionNotFound(detail + suffix),
            Error::ClaimFenceRefused(detail) => Error::ClaimFenceRefused(detail + suffix),
            Error::Validation(detail) => Error::Validation(detail + suffix),
            Error::ReservedTag(detail) => Error::ReservedTag(detail + suffix),
            Error::ReservedNote(detail) => Error::ReservedNote(detail + suffix),
            Error::TitleTooLong(detail) => Error::TitleTooLong(detail + suffix),
            error @ (Error::TaskRevisionMismatch(_)
            | Error::TaskChildrenRevisionMismatch(_)
            | Error::TaskParentRevisionMismatch(_)) => error,
            Error::RetainedOwnership(detail) => Error::RetainedOwnership(detail + suffix),
            Error::RetainedInput(detail) => Error::RetainedInput(detail + suffix),
            Error::RetainedPublicationUnsupported(detail) => {
                Error::RetainedPublicationUnsupported(detail + suffix)
            }
            Error::RetainedHistoryBlocked(detail) => Error::RetainedHistoryBlocked(detail + suffix),
            Error::RetainedStaleBasis(detail) => Error::RetainedStaleBasis(detail + suffix),

            Error::OpenDependencies(id, detail) => Error::OpenDependencies(id, detail + suffix),
            Error::OpenDescendants(id, detail) => Error::OpenDescendants(id, detail + suffix),
            Error::OpenGoalMembers(id, detail) => Error::OpenGoalMembers(id, detail + suffix),
            Error::UnresolvedGoalMembers(id, detail) => {
                Error::UnresolvedGoalMembers(id, detail + suffix)
            }
            Error::DecayedGoalMembers(id, detail) => Error::DecayedGoalMembers(id, detail + suffix),
            Error::GoalMembershipCycle(id, detail) => {
                Error::GoalMembershipCycle(id, detail + suffix)
            }
            Error::InvalidTransition(from, to) => Error::InvalidTransition(from, to + suffix),
            Error::Cycle(detail) => Error::Cycle(detail + suffix),
            Error::Ambiguous(detail) => Error::Ambiguous(detail + suffix),
            Error::DocNotFound(detail) => Error::DocNotFound(detail + suffix),
            Error::SpecialFile(detail) => Error::SpecialFile(detail + suffix),
            Error::Reference { kind, detail } => Error::Reference {
                kind,
                detail: detail + suffix,
            },
            Error::RefNotFound(detail) => Error::RefNotFound(detail + suffix),
            Error::RefOutputMissing(detail) => Error::RefOutputMissing(detail + suffix),
            Error::RefCitesAttachment(detail) => Error::RefCitesAttachment(detail + suffix),
            Error::RefNotText(detail) => Error::RefNotText(detail + suffix),
            Error::ConcurrentModification(id, path) => {
                Error::ConcurrentModification(id, path + suffix)
            }
            Error::Claimed(id, detail) => Error::Claimed(id, detail + suffix),
            Error::StaleCopy(detail) => Error::StaleCopy(detail + suffix),
            Error::Moved(detail) => Error::Moved(detail + suffix),
            Error::MovePending(detail) => Error::MovePending(detail + suffix),
            Error::RetiredProject(detail) => Error::RetiredProject(detail + suffix),
            Error::OpenTasks(detail) => Error::OpenTasks(detail + suffix),
            Error::UnreadableCheckout(detail) => Error::UnreadableCheckout(detail + suffix),
            Error::NotRegisteredCheckout(detail) => Error::NotRegisteredCheckout(detail + suffix),
            Error::CheckoutConflict(detail) => Error::CheckoutConflict(detail + suffix),
            Error::RecordsMoved(detail) => Error::RecordsMoved(detail + suffix),
            Error::RecordsUnpaired(detail) => Error::RecordsUnpaired(detail + suffix),
            Error::RecordsInTree(detail) => Error::RecordsInTree(detail + suffix),
            Error::Halted(detail) => Error::Halted(detail + suffix),
            Error::ParkInvalidated(detail) => Error::ParkInvalidated(detail + suffix),
            Error::NestedLane(detail) => Error::NestedLane(detail + suffix),
            Error::NeedHeld(detail) => Error::NeedHeld(detail + suffix),
            Error::UnknownNeed(detail) => Error::UnknownNeed(detail + suffix),
            Error::UnknownGroup(detail) => Error::UnknownGroup(detail + suffix),
            Error::Editor(detail) => Error::Editor(detail + suffix),
            Error::InvalidAttachmentName(detail) => Error::InvalidAttachmentName(detail + suffix),
            Error::AttachmentExists(detail) => Error::AttachmentExists(detail + suffix),
            Error::AttachmentMissing(detail) => Error::AttachmentMissing(detail + suffix),
            Error::AttachmentUnsafe(detail) => Error::AttachmentUnsafe(detail + suffix),
            Error::AttachmentTooLarge(detail) => Error::AttachmentTooLarge(detail + suffix),
            Error::MultipartUncuttable(detail) => Error::MultipartUncuttable(detail + suffix),
            Error::MultipartTooLarge(detail) => Error::MultipartTooLarge(detail + suffix),
            Error::MultipartValidatorsUndeclared(detail) => {
                Error::MultipartValidatorsUndeclared(detail + suffix)
            }
            Error::MultipartMember(detail) => Error::MultipartMember(detail + suffix),
            Error::MultipartRemovalUnpublished(detail) => {
                Error::MultipartRemovalUnpublished(detail + suffix)
            }
            Error::MultipartNotText(detail) => Error::MultipartNotText(detail + suffix),
            Error::MultipartInvalidContent(detail) => {
                Error::MultipartInvalidContent(detail + suffix)
            }
            Error::ClipboardUnavailable(detail) => Error::ClipboardUnavailable(detail + suffix),
            Error::ClipboardNoImage(detail) => Error::ClipboardNoImage(detail + suffix),
            Error::ArchiveUnverified(detail) => Error::ArchiveUnverified(detail + suffix),
            Error::StagedSnapshot(detail) => Error::StagedSnapshot(detail + suffix),
            Error::CheckoutMissing(detail) => Error::CheckoutMissing(detail + suffix),
            Error::WorktreeOrphaned(detail) => Error::WorktreeOrphaned(detail + suffix),
            Error::Io(detail) => Error::Io(detail + suffix),
            Error::RequiresPretty(detail) => Error::RequiresPretty(detail + suffix),
            Error::EmptyGitMarker { marker, detail } => Error::EmptyGitMarker {
                marker,
                detail: detail + suffix,
            },
            Error::NoProjectEmptyGit {
                dir,
                marker,
                detail,
            } => Error::NoProjectEmptyGit {
                dir,
                marker,
                detail: detail + suffix,
            },
            error @ (Error::NoProject(_)
            | Error::RecordsOnTitan
            | Error::SummaryRequiresJson
            | Error::SummaryTooLarge
            | Error::ShowSummaryRequiresJson
            | Error::ShowSummaryTooLarge) => error,
        }
    }

    /// Names the owning project on a cross-project parse failure without changing the error kind.
    pub fn in_project(self, prefix: &str) -> Error {
        match self {
            Error::Parse { file, detail } => Error::Parse {
                file: format!("project {prefix}: {file}"),
                detail,
            },
            Error::UnsupportedRecordVersion { id, path, format } => {
                Error::UnsupportedRecordVersion {
                    id,
                    path: format!("project {prefix}: {path}"),
                    format,
                }
            }
            other => other,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            #[cfg(test)]
            Error::Intent(f) => f.kind(),
            Error::SummaryRequiresJson => "summary_requires_json",
            Error::SummaryTooLarge => "summary_too_large",
            Error::ShowSummaryRequiresJson => "show_summary_requires_json",
            Error::RequiresPretty(_) => "requires_pretty",
            Error::ShowSummaryTooLarge => "show_summary_too_large",
            Error::NoProject(_) | Error::NoProjectNext { .. } => "no_project",
            Error::Config(_) => "config",
            Error::RecordsOnTitan => "records_on_titan",
            Error::IdentityInvalid(_) => "identity_invalid",
            Error::IdentityPrefixMismatch(_) => "identity_prefix_mismatch",
            Error::IdentityCommitted(_) => "identity_committed",
            Error::RootDetached(_) => "root_detached",
            Error::TaskNotFound(_) | Error::TaskNotFoundNext { .. } => "task_not_found",
            Error::UnresolvableId(_) => "unresolvable_id",
            Error::InvalidId(..) => "invalid_id",
            Error::Parse { .. } => "parse",
            Error::UnsupportedRecordVersion { .. } => "unsupported_record_version",
            Error::DecisionConflict(_) => "decision_conflict",
            Error::DecisionHeld(_) => "decision_held",
            Error::StaleScope(_) => "stale_scope",
            Error::DecisionNotFound(_) => "decision_not_found",
            Error::ClaimFenceRefused(_) => "claim_fence_refused",
            Error::Validation(_) => "validation",
            Error::ReservedTag(_) => "reserved_tag",
            Error::ReservedNote(_) => "reserved_note",
            Error::TitleTooLong(_) => "title_too_long",
            Error::TaskRevisionMismatch(_) => "task_revision_mismatch",
            Error::TaskChildrenRevisionMismatch(_) => "task_children_revision_mismatch",
            Error::TaskParentRevisionMismatch(_) => "task_parent_revision_mismatch",
            Error::RetainedOwnership(_) => "retained_ownership",
            Error::RetainedInput(_) => "retained_input",
            Error::RetainedPublicationUnsupported(_) => "retained_publication_unsupported",
            Error::RetainedHistoryBlocked(_) => "retained_history_blocked",
            Error::RetainedStaleBasis(_) => "retained_stale_basis",

            Error::OpenDependencies(..) => "open_dependencies",
            Error::OpenDescendants(..) => "open_descendants",
            Error::OpenGoalMembers(..) => "open_goal_members",
            Error::UnresolvedGoalMembers(..) => "unresolved_goal_members",
            Error::DecayedGoalMembers(..) => "decayed_goal_members",
            Error::GoalMembershipCycle(..) => "goal_membership_cycle",
            Error::InvalidTransition(..) => "invalid_transition",
            Error::Cycle(_) => "cycle",
            Error::Ambiguous(_) => "ambiguous",
            Error::DocNotFound(_) => "doc_not_found",
            Error::SpecialFile(_) => "special_file",
            Error::Reference { kind, .. } => kind,
            Error::RefNotFound(_) => "ref_not_found",
            Error::RefOutputMissing(_) => "ref_output_missing",
            Error::RefCitesAttachment(_) => "ref_cites_attachment",
            Error::RefNotText(_) => "ref_not_text",
            Error::ConcurrentModification(..) => "concurrent_modification",
            Error::Claimed(..) => "claimed",
            Error::StaleCopy(_) => "stale_copy",
            Error::Moved(_) => "moved",
            Error::MovePending(_) => "move_pending",
            Error::RetiredProject(_) => "retired_project",
            Error::OpenTasks(_) => "open_tasks",
            Error::UnreadableCheckout(_) => "unreadable_checkout",
            Error::CheckoutMissing(_) => "checkout_missing",
            Error::WorktreeOrphaned(_) => "worktree_orphaned",
            Error::NotRegisteredCheckout(_) => "not_registered_checkout",
            Error::CheckoutConflict(_) => "checkout_conflict",
            Error::RecordsMoved(_) => "records_moved",
            Error::RecordsUnpaired(_) => "records_unpaired",
            Error::RecordsInTree(_) => "records_in_tree",
            Error::Halted(_) => "halted",
            Error::ParkInvalidated(_) => "park_invalidated",
            Error::NestedLane(_) => "nested_lane",
            Error::NeedHeld(_) => "need_held",
            Error::UnknownNeed(_) => "unknown_need",
            Error::UnknownGroup(_) => "unknown_group",
            Error::Editor(_) => "editor",
            Error::InvalidAttachmentName(_) => "invalid_attachment_name",
            Error::AttachmentExists(_) => "attachment_exists",
            Error::AttachmentMissing(_) => "attachment_missing",
            Error::AttachmentUnsafe(_) => "attachment_unsafe",
            Error::AttachmentTooLarge(_) => "attachment_too_large",
            Error::MultipartUncuttable(_) => "multipart_uncuttable",
            Error::MultipartTooLarge(_) => "multipart_too_large",
            Error::MultipartValidatorsUndeclared(_) => "multipart_validators_undeclared",
            Error::MultipartMember(_) => "multipart_member",
            Error::MultipartRemovalUnpublished(_) => "multipart_removal_unpublished",
            Error::MultipartNotText(_) => "multipart_not_text",
            Error::MultipartInvalidContent(_) => "multipart_invalid_content",
            Error::ClipboardUnavailable(_) => "clipboard_unavailable",
            Error::ClipboardNoImage(_) => "clipboard_no_image",
            Error::ArchiveUnverified(_) => "archive_unverified",
            Error::StagedSnapshot(_) => "staged_snapshot",
            Error::Io(_) | Error::EmptyGitMarker { .. } | Error::NoProjectEmptyGit { .. } => "io",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
