//! Kapel sessions: parameters, the session record, starts and sessions outside Kapel (R-004, R-009, R-013, R-015, R-057, R-095).

pub mod assigned;
pub mod bashguard;
pub mod capcheck;
pub mod codetools;
pub mod decision;
pub mod folderrule;
pub mod guarded;
pub mod hardguard;
pub mod keptrules;
pub mod launchargs;
pub mod note;
pub mod oldestopen;
pub mod openrequest;
pub mod outside;
pub mod overview;
pub mod params;
pub mod plantools;
pub mod pushguard;
pub mod record;
pub mod registry;
pub mod rolemodel;
pub mod runcap;
pub mod scope;
pub mod sourcetools;
pub mod start;
pub mod startcenter;
pub mod startflags;
pub mod startowner;
pub mod startreview;
pub mod startset;
pub mod startsub;
pub mod startsystem;
pub mod state;
pub mod stategroup;
pub mod stream;
pub mod toolserver;
pub mod wake;
pub mod workerinput;
pub mod workrules;
pub mod workway;
pub mod writeguard;

/// Name of the harness wrapper that session events name: the one connected harness (R-130, R-131).
pub(crate) const HARNESS: &str = "claude-code";

pub use assigned::{HandIn, HandInRefusal, TaskRefusal, given_out, hand_in};
pub use bashguard::{BashRefused, check_command_on};
pub use capcheck::{DeviceCaps, RejectReason, StartCheck, check_start, rejected_event, required_for};
pub use codetools::CodeTools;
pub use decision::{
    Asker, Class, Decision, Effect, Pattern, PermRequest, PermRule, Route, decide, route_question, to_answer,
};
pub use folderrule::{RootInFolder, check_folder_on};
pub use guarded::decide_guarded;
pub use hardguard::{
    Launch, LaunchError, LineCounter, SessionExtras, answer_hook, guard_hooks, session_rule, session_rule_with,
};
pub use keptrules::keep_rules;
pub use launchargs::launch_args;
pub use note::{Note, Notes};
pub use openrequest::{OpenAnswerError, OpenRequests, OwnerReply, ReplyError, answer_for, answer_open};
pub use outside::{ListingError, OutsideSession, SeenSession, outside_sessions, parse_listing};
pub use overview::{Overview, SessionRow, session_rows, sessions_by_state};
pub use params::{Effort, ParamError, Permissions, RoleVariant, SystemRef, variant_for};
pub use plantools::{PlanTools, SessionBrief, brief_of};
pub use pushguard::{guard_main, push_refusal};
pub use record::{NewSession, SessionError, SessionRecord};
pub use registry::{Entry, Registry, created_event};
pub use rolemodel::{Change, ModelRole, RoleModelError, RoleModels};
pub use runcap::{CapReached, RunCap, ZeroCap};
pub use scope::{Overlap, Scope, check_new_scope};
pub use sourcetools::SourceTools;
pub use start::{Refused, StartError, Started, WorkerRequest, start_executor};
pub use startcenter::start_center;
pub use startflags::{SessionGift, SessionHook, SettingsError, SubRole, gift_args};
pub use startowner::{owner_rules, start_owner};
pub use startreview::start_reviewer;
pub use startset::{StartItem, check_start_set, is_system};
pub use startsub::{SubcenterStart, start_subcenter};
pub use startsystem::start_system_author;
pub use state::{SessionState, TransitionError, Trigger, next};
pub use stategroup::{ALL, Group, QUESTION_TOOL, group_of};
pub use stream::{NewEvent, map_incoming};
pub use toolserver::{TOOL_SERVER, ToolSet, ToolSpec, respond};
pub use wake::{WaitDecision, WaitInput, decide_wait};
pub use workerinput::{InputError, WorkerInput, check_worker_input};
pub use workrules::{author_rules, center_rules, executor_rules, reviewer_rules};
pub use workway::{PrepareTasks, WayError, WayOfWork, WayTable};
pub use writeguard::{WriteRefused, check_write_on};
