# Standards and practices Kapel follows or relies on

What this is: a list of the standards, specifications and established practices that Kapel (the product) and the way Kapel is being built (units, gate, review, merge, journal) follow or take ideas from, part by part, with an honest status. Written 2026-12-03 at the owner's request. Kapel claims no formal conformance to any standard and holds no certification. Rows marked "not checked" and "gap" were compared with the program again on 2026-12-04.

## How to read the status

Each part of a standard gets one status from this fixed list:

- **followed - checked**: the product (or the build tooling in `tools/`) does it, and a named test or check in this repository shows it.
- **followed - not checked**: a requirement asks for it, but no test proves the product does it. This also covers logic that has unit tests but is not yet called by the running program (found by searching the crates that wire the program: `kapel`, `kapel-wire`, `kapel-core`, `kapel-pages`); such places are marked "logic only".
- **relied on**: used as the source of an idea; no claim that Kapel conforms.
- **not followed / gap**: a relevant part that Kapel does not do; the gap is named.

Clause numbers deeper than three levels are written with a slash after the third level: `6.6.2/2.3` means sub-clause 2.3 inside clause 6.6.2 of the standard. Where a clause was not read in the primary text, it says "not verified".

Words: "the build" means the work that builds Kapel itself with the bootstrap tools (`tools/bm`, `tools/bmboot/`); "the product" means the Rust crates under `crates/`.

## Summary table

| # | Standard or practice | Part used | Where in Kapel | Status |
|---|---|---|---|---|
| 1 | ISO/IEC/IEEE 29148:2018 | 5.2.7 wording (no vague words, no TBD, "what" not "how") | R-025; `kapel-reqs` form and wording; `tools/req_check.py` | followed - checked |
| 2 | ISO/IEC/IEEE 29148:2018 | 5.2.8 attributes: unique id, rationale | R-025; `### R-NNN`, Source, Origin fields | followed - checked |
| 3 | ISO/IEC/IEEE 29148:2018 | 6.5.2 a way of verification for each requirement | R-025; the Check field | followed - checked |
| 4 | ISO/IEC/IEEE 29148:2018 | upward traceability (each plan item has a parent requirement) | R-032; plan validation; bootstrap give-out check | followed - checked |
| 5 | ISO/IEC/IEEE 29148:2018 | 6.6.2 baselines and change records "what and why" | R-028, R-031; `kapel-reqs` baseline | followed - not checked (logic only) |
| 6 | ISO/IEC/IEEE 29148:2018 | 6.6.2/1 impact assessment before a change | R-046; `kapel-reqs` impact | followed - checked |
| 7 | ISO/IEC/IEEE 29148:2018 | 6.6.3 measures: volatility, parents without children | R-105; metrics catalogue | followed - checked (definitions) |
| 8 | ISO/IEC/IEEE 29148:2018 | downward traceability to tests; information items BRS/StRS/SyRS/SRS; declared tailoring (Annex C) | - | not followed / gap |
| 9 | ISO/IEC/IEEE 15288 and 12207 | process framework, only as quoted inside 29148 | - | relied on |
| 10 | NIST SP 800-218 (SSDF) | PO.3.3 tools generate a record of their actions | R-098, R-099; journal | followed - checked |
| 11 | NIST SP 800-218 (SSDF) | PO.5.1 separate and protect each environment | R-070; gate sandbox, per-project store | followed - checked |
| 12 | NIST SP 800-218 (SSDF) | PS.1.1 code stored with least privilege | R-057, R-077; reviewer write ban; branch protection rule | followed - checked; protection on the server: not followed / gap |
| 13 | NIST SP 800-218 (SSDF) | PW.7 code review; PW.8 testing | R-053, R-057, R-058; gate, review, merge | followed - checked |
| 14 | NIST SP 800-218 (SSDF) | PS.2.1 integrity data for releases; PS.3.1 archive; PS.3.2 provenance and SBOM; RV group | - | not followed / gap |
| 15 | SLSA 1.2 | Build track idea: record how a result was built; L1 provenance | R-055, R-100 | relied on; provenance itself: not followed / gap |
| 16 | DORA metrics | change fail rate, recovery time, rework rate; small batches | R-035, R-105 | relied on; deployment frequency and lead time: not followed / gap |
| 17 | OpenTelemetry semantic conventions for CI/CD | names of run and task fields | R-100 | relied on |
| 18 | Event sourcing (Fowler) | state rebuilt from an append-only event log | R-031, R-099, R-116 | followed - checked |
| 19 | JSON Lines | one JSON value per line, UTF-8, newline | journal file | followed - checked |
| 20 | SHA-256 | fingerprint chain of journal lines | R-099 | followed - checked |
| 21 | RFC 3339 / ISO 8601 | time stamps for interchange | journal time | not followed / gap |
| 22 | Semantic Versioning 2.0.0 | items 2 and 3: X.Y.Z form, released content never changes | R-080, R-082; `kapel-merge` version | followed - checked |
| 23 | Semantic Versioning 2.0.0 | items 1, 6-8: public API, numbers by compatibility | - | not followed / gap |
| 24 | Merge queue rule ("check the combination before it reaches main") | merge only after a check on top of the fresh main | R-074, R-075, R-079; `tools/bmboot/merge.py`; `kapel-merge` queue, bisect | followed - checked |
| 25 | Speculative gating window (Zuul, merge trains) | window halves on failure, grows on success | R-074; `kapel-wire` mergewindow | followed - checked |
| 26 | Small changes (Google code review guide; DORA small batches) | unit size limit counted by the program | R-035; gate step "unit size" | followed - checked |
| 27 | Independent review | fresh read-only reviewer, verdict required to merge | R-027, R-057; review gate; merge | followed - checked |
| 28 | Mutation testing on changed lines (Google) | mutants only on changed covered lines, at most one per line | R-056; `kapel-code` mutants | followed - not checked (logic only); the build runs no mutants |
| 29 | Result reuse by input fingerprint (Bazel-style cache) | the same input is not run twice | R-055; `kapel-gate` results | followed - checked |
| 30 | Flaky test detection | one input, two outcomes = flaky | R-064; gate "one commit one outcome" | followed - checked |
| 31 | Test selection with a safe fallback | wider set when the selection is empty, failed or uncertain | R-053; `kapel-gate` selection | followed - not checked (logic only) |
| 32 | Model Context Protocol (MCP) and JSON-RPC 2.0 | Kapel's tool server inside a session | R-005, R-015; `kapel-sessions` tool server | followed - checked, with two named deviations |
| 33 | Architecture decision records (Nygard) | record of context, options, decision, consequences | R-029; stack record; `docs/requirements-decisions.md` | relied on |
| 34 | Kanban: limit work in progress | started units limited by capacity | R-039; task list | relied on |
| 35 | Trunk-based development | short-lived unit branches into one main branch | R-050, R-077 | relied on |
| 36 | Vertical slicing (INVEST, story splitting) | vertical cut by default, horizontal only with a contract | R-036; give-out check | relied on (checked in the give-out logic) |
| 37 | Spec-driven order (GitHub Spec Kit) | principles, then "what", then stack, then plan | R-109, R-113 | relied on |
| 38 | Characterization tests (Feathers) | safety-net tests and "known red" before changing an existing project | R-111, R-112 | not followed / gap |
| 39 | Hard checks over text rules | a rule a machine can check lives in a check, not in text | R-085, R-087, R-094; lints, gate | followed - checked |

Counts over these 39 rows (a row with two statuses is counted by its first): followed - checked 22; followed - not checked 3; relied on 9; not followed / gap 5. Several "relied on" and "followed" rows also name a gap inside the row.

## 1. ISO/IEC/IEEE 29148:2018 - requirements engineering

What it is: the international standard for requirements engineering of systems and software: properties of good requirements, attributes, processes, and the information items (specifications) a project produces.

Read from the full text (PDF) in earlier research: clauses 4, 5.1-5.4, 6.1-6.6, the start of 7, 8-9 and Annexes A-C. Clause 6.6.1 (overview of 6.6) was not read.

- **5.2.7 Requirements language** (shall avoid vague terms: superlatives, subjective words, loopholes such as "if possible", open-ended phrases, incomplete references) and **5.2.6 note 2** (a set is not complete while TBD/TBR remain). R-025 asks that each requirement has no deferred phrasings and no vague words from a list, and that "What" says what, not how. Mechanism: `tools/req_check.py` (form check) and its Rust counterpart `crates/kapel-reqs` (`form.rs`, `wording.rs`). Tests: `wording.rs` `every_default_word_is_a_hit_in_any_case`, `a_phrase_is_matched_whole`, `each_code_word_quoted_in_what_is_a_hit`, and `the_repository_requirements_pass`, which runs the form check on `docs/requirements.md` inside `cargo test` and so inside every gate. Run on 2026-12-03: `requirements 142, findings 0`. Limit: the word list is shorter than the standard's categories (the requirements file says so itself); a fresh reviewer covers the rest. Status: **followed - checked**.
- **5.2.8 Requirement attributes** (should: unique identifier that never changes and is never reused; rationale; owner; priority; risk; type). Kapel keeps the identifier (`R-NNN`, the check refuses numbers that do not grow), a source (rationale) and an origin ("owner's view", "owner's decision", "derived", closed list checked by the form check). Priority, risk and difficulty are not kept. Test: `form.rs` `a_first_heading_r_000_does_not_grow`, `every_kind_of_finding_is_reported_in_document_order`. Status: **followed - checked** for id and rationale; the other attributes are not used (allowed: 5.2.8 is a "should").
- **6.5.2 Verification** (choose a method of verification when the requirement is written: inspection, analysis or simulation, demonstration, test). Every requirement has a "Check" line, and the form check refuses a requirement without it (`form.rs` `a_requirement_without_a_way_to_check_is_named_by_number`). Kapel names its methods "test", "inspection", "experiment", which are not the standard's four words. Status: **followed - checked**.
- **Upward traceability** (6.4.3 and 6.5.1: each lower requirement traces to its parent). R-032: a plan item is accepted only with a parent. Build: `tools/bmboot/plan.py` `give_out_check` refuses a unit whose item has no parent; every `[[item]]` in `plan/plan.toml` has `parent = [...]`. Product: `kapel-plan` `validate.rs` (`item_parents_must_be_other_items`, `unlisted_remark_and_version_parents_are_unknown`). Status: **followed - checked**.
- **6.6.2 Configuration management** (shall: requirements are configuration managed; changes are captured in documented baselines with what changed and the rationale) and the four baselines (functional, allocated, developmental, product). R-028 asks for a baseline version of the requirements with a "what and why" record; R-031 asks that each plan change records what, why, what it affects. Product logic: `kapel-reqs` `baseline.rs` (`versions_grow_by_one_and_history_is_kept`), but nothing in the running program calls it yet. Build: the requirements file still says "draft for review"; whether a `requirements-vN` tag exists was not checked (git was not run for this document). The plan's history is the git history of `plan/plan.toml`. Status: **followed - not checked (logic only)**.
- **6.6.2/1 Change process** (a proposed change goes through impact assessment, review and approval; tone "has to be managed", not "shall"). R-046: the impact of a changed view is computed by the links of the plan. Product logic: `kapel-reqs` `impact.rs` (`a_view_linked_to_two_of_five_running_units_names_them_and_the_rest_go_on`), used by the program since 2026-12-04 (test `a_confirmed_view_redirects_only_the_affected_running_unit`). Who approves is set by R-045 (owner's word for items with the owner's view). Status: **followed - checked**.
- **6.6.3 Measurement** (useful measures: quality, quantity, volatility of requirements; traceability measures such as parents without children; closure of TBD/TBR). R-105 lists `plan_volatility`, `items_without_parent`, `plan_growth`. Test: `kapel-metrics` `catalogue.rs` `all_distinct_with_definition_and_sources` (each metric has a definition and source events). Whether the numbers are computed correctly from a real journal is a separate test of R-105, not looked at here. Status: **followed - checked (definitions)**.
- **Gaps.** (a) Downward traceability from a requirement to the tests that verify it (an RTM or verification cross-reference matrix, 6.5.2): a unit names its requirement and its own check, but there is no table "requirement -> tests" and nothing measures coverage of requirements by tests. (b) The information items of clause 7 (BRS, StRS, SyRS, SRS): Kapel has one requirements file; the standard allows a different layout but then asks for declared tailoring by Annex C, which Kapel has not written. (c) Stakeholder validation (6.3 and 6.4): R-026 asks the owner to confirm only the requirements marked "owner's view"; the requirements file says this confirmation is still pending. Status: **not followed / gap**.

## 2. ISO/IEC/IEEE 15288 and 12207 - life cycle processes

What they are: the process frameworks for systems (15288) and software (12207) life cycles. 12207:2017 is superseded by an edition of 2026 (IEEE page, read in earlier research).

Only what 29148 quotes from them was read (the requirements, configuration, information and measurement processes). Kapel's unit path (R-050) and change records do the same kind of work, but no clause of 15288 or 12207 was compared with Kapel. Status: **relied on**.

## 3. NIST SP 800-218 - Secure Software Development Framework (SSDF) 1.1

What it is: a set of outcome-based secure development practices in four groups: Prepare the Organization (PO), Protect the Software (PS), Produce Well-Secured Software (PW), Respond to Vulnerabilities (RV). It says it does not prescribe how to implement a practice. Task statements below were read from the PDF on 2026-12-03.

- **PO.3.3** "Configure tools to generate artifacts of their support of secure software development practices as defined by the organization." Kapel's event journal records every event of the unit path (R-098) and cannot be changed (R-099). Build: `tools/bmboot/journal.py` appends one event per line with fsync and a time set by the program; test `test_journal_appends_with_time_and_status`. Product: `kapel-journal` `write.rs` (`two_events_two_lines_in_order_with_nondecreasing_time`, `staged_events_are_written_only_by_commit_and_the_chain_verifies`), `event.rs` (`time_cannot_be_set_from_outside`). Status: **followed - checked**. Gap inside: no retention policy for the journal (the requirements list retention as "desirable, not required").
- **PO.5.1** "Separate and protect each environment involved in software development." R-070 (clean separate run environment; listed as a candidate for later). Product: `kapel-runs` `sandbox.rs` (only the step's folders writable; `the_home_and_its_parents_are_refused`), `store.rs` (a store per project, `the_merge_build_is_apart_from_the_build`). Build: each unit has its own worktree and its own `target/`; the merge runs in a separate worktree. Status: **followed - checked** (the R-070 experiment across two projects on one device was not run).
- **PS.1.1** "Store all forms of code ... based on the principle of least privilege so that only authorized personnel, tools, services, etc. have access." Kapel: the reviewer has no write tools (R-057; `kapel-gate` `reviewban.rs` `list_with_write_is_refused_naming_it`, used by the program); only the merge queue may move main (R-077; `kapel-merge` `protect.rs` `agent_is_refused_every_update_of_main`, used for agent sessions: `a_served_executor_cannot_push_main`); a sub-center writes only inside its worktrees (R-016; `kapel-sessions` `writeguard.rs`). Build: `tools/bm` always runs the tools from the main checkout, so a unit cannot run its own copy of the gate; main moves only by a fast-forward inside `bm merge`. Whether the build's main branch is protected on the server was not checked. Status: **followed - checked** for the reviewer ban; **followed - checked** for agent sessions; no protection is set up on the server.
- **PW.7** (code review and/or code analysis, record and triage the issues) and **PW.8** (executable code testing, record the results). Build: `tools/bmboot/merge.py` refuses a unit without a green gate and a "pass" verdict on the same commit (`test_merge_refused_without_gate_or_verdict`); the gate runs format, lock file, clippy with `-D warnings`, the workspace tests and more (`gate.py` `steps`). Product: R-053, R-057, R-058 (`kapel-gate` `review.rs`, `readfacts`, `steps`). Kapel's review asks "is it more complex than needed now"; it is not a review against secure coding standards as PW.7.2 describes. Status: **followed - checked** (review and testing exist and are enforced); the security angle of PW.7.2 is a gap.
- **Gaps.** PS.2.1 (publish integrity data such as hashes for release files), PS.3.1 (archive what is needed for each release), PS.3.2 (provenance for all components, for example an SBOM): Kapel makes no releases yet (R-082 notes that no compiled releases are planned for now) and has no provenance or SBOM. The RV group (vulnerability disclosure, analysis and response) has no counterpart. Status: **not followed / gap**.

## 4. SLSA 1.2 - supply-chain levels for software artifacts

What it is: a specification with levels for build integrity. Build L1: "Package has provenance showing how it was built"; L2 and L3 add signed provenance and a hardened build platform.

Kapel took the idea of recording the inputs of a build: a run result is stored by the fingerprint of its input (code and environment package version, R-055), and each event names the commit and package version (R-100). Kapel does not produce SLSA provenance for any artifact. Status: **relied on**; provenance: **not followed / gap**.

## 5. DORA metrics

What it is: the five software delivery metrics of the DORA research program: change lead time, deployment frequency, failed deployment recovery time, change fail rate, deployment rework rate. The 2024 report links AI adoption to lower delivery stability and names small batch sizes as a basic remedy (a hypothesis of the authors, not a measured cause).

Kapel's R-105 has `failed_release_share`, `recovery_time` and `rework_share`, but with its own meanings: recovery time is from a red main branch to the next green one (DORA: from a failed deployment), rework share counts units that went back to running (DORA: unplanned deployments caused by an incident). The small-batch idea is enforced through the unit size limit (row 26). Status: **relied on**. Deployment frequency and change lead time are not in the metric set: **not followed / gap**.

## 6. OpenTelemetry semantic conventions for CI/CD

What it is: open naming conventions for CI/CD pipeline runs, tasks and metrics (status "Release Candidate" when read on 2026-11-29).

The event fields of R-100 (who, device, three times, outcome, cause) were drawn up after reading these conventions and SLSA. Kapel uses its own field names and has no OpenTelemetry export. Status: **relied on**.

## 7. Event sourcing

What it is: an architecture pattern (described by Martin Fowler) in which all changes are stored as a sequence of events and the current state is rebuilt from them.

R-031 (the plan state is a view of the journal), R-099 (after a stop the state is the same), R-116 (after a restart work is restored from the journal). Product tests: `kapel-journal` `state.rs` `same_file_read_twice_gives_equal_state`; `kapel-wire` `settingslog.rs` `value_and_list_changes_replay_after_reopening`; `systemgate.rs` `rebuilt_store_gives_the_same_gate_mark`. Build: unit statuses live only in the journal (`plan.py` header: "Statuses are not in the file"). Exception: in the build the plan itself is a file changed by hand by the center, not a view of the journal. Status: **followed - checked**.

## 8. JSON Lines

What it is: a text format: UTF-8, each line one valid JSON value, lines separated by `\n`.

The journal is a JSONL file in the build (`journal.py`) and in the product (`kapel-journal` `write.rs`: `two_events_two_lines_in_order_with_nondecreasing_time`, `complete_last_record_without_newline_gets_one`). Status: **followed - checked**.

## 9. SHA-256 fingerprint chain

What it is: SHA-256 is a standard hash function (specified in NIST FIPS 180-4; that text was not read for this document).

Each product journal line stores the SHA-256 of the previous line, so a changed, removed or inserted record is found when reading (R-099). Tests: `kapel-journal` `chain.rs` `fingerprint_is_sha256_hex`, `read.rs` `reopened_journal_continues_the_chain`, `write.rs` `torn_fragment_is_cut_before_append_and_chain_verifies`. The chain detects changes; it does not prevent them, and it is not signed. The bootstrap journal of the build has no chain. Status: **followed - checked** (product).

## 10. RFC 3339 and ISO 8601 - time stamps

What they are: ISO 8601 is the international date and time format; RFC 3339 is its internet profile. RFC 3339 section 5.6 requires a colon in the offset (`+08:00`).

The product journal stores time as milliseconds since the Unix epoch (`kapel-journal` `event.rs`, field `at_ms`): not a date-time text. The bootstrap journal writes `%Y-%m-%dT%H:%M:%S%z`, which gives an offset without a colon (`+0300`) and so is not RFC 3339. Whether that mixed form is valid ISO 8601 was not verified (the ISO text is paid). Status: **not followed / gap** (no exchange format is defined for times leaving Kapel).

## 11. Semantic Versioning 2.0.0

What it is: a specification for version numbers MAJOR.MINOR.PATCH whose increments carry compatibility meaning.

- Item 2 (X.Y.Z, non-negative integers, each element increases) and item 3 ("Once a versioned package has been released, the contents of that version MUST NOT be modified. Any modifications MUST be released as a new version"). `kapel-merge` `version.rs` (`parse_and_order`, `green_snapshots_get_next_patch`) and `ownerno.rs` (`rollback_restores_previous_stable_as_new_version`: a rollback releases the old code under a higher number, R-082). Status: **followed - checked**.
- Items 1 and 6-8 (declare a public API; raise patch, minor or major by the kind of change). Kapel raises the patch number on every green snapshot (R-080) whatever the change was, and declares no public API. Status: **not followed / gap**. Using SemVer meaning would need a rule for when the center or the owner raises minor and major.

## 12. Merge queue rule and speculative gating

What it is: an established practice (the "not rocket science" rule, bors, GitHub merge queue, GitLab merge trains, Zuul gating): a change enters main only after it was tested on top of the current main together with the changes ahead of it; a failed change is removed and the rest are tested again.

- Build: `tools/bmboot/merge.py` is a queue of one: it merges the unit onto the current main in a separate worktree, runs the full gate there, and moves main only by a fast-forward if main did not move meanwhile. Tests: `test_merge_green_sets_done`, `test_merge_refused_without_gate_or_verdict`, `test_merge_regenerates_conflicting_code_map`. Product: `kapel-merge` `queue.rs` (`red_second_is_removed_and_rest_rechecked`, `stale_base_changes_nothing`) and `bisect.rs` (`third_of_four_breaks`, R-079), both used by the program. Status: **followed - checked**.
- The adaptive check window of R-074 (halve on failure, grow by one on success, capped by free capacity; similar to Zuul's speculative execution and GitLab's parallel trains): `kapel-merge` `window.rs` (`failure_halves`, `success_grows_within_capacity`), and since 2026-12-04 the program uses a window folded from the journal (`kapel-wire` `mergewindow.rs`, `kapel` `mergestack.rs`: `a_red_second_of_three_stacked_merges_fails_alone_and_the_others_merge`). Status: **followed - checked**.

## 13. Small changes

What it is: Google's code review guide says a change should be "one self-contained change", "100 lines is usually a reasonable size" and "1000 lines is usually too large"; DORA 2024 names small batch sizes as a basic.

R-035: a unit is one finished thing, code and tests together, under a size limit counted by the program on formatted code without blank and comment lines. Build gate: step "unit size" (`gate.py` `code_lines_added`, `format_skips_added`); tests `test_size_counts_code_not_comments_or_blank_lines`, `test_format_skip_is_counted`, `test_review_fail_adds_the_fix_tolerance`. Note: R-035 names 100 lines as the default; the build's current setting in `plan/plan.toml` is `unit_size_limit = 150` (raised by the center, reason recorded there), with a cut target of 100. Status: **followed - checked**.

## 14. Independent review

What it is: an established practice: every change is reviewed by someone who did not write it (Google code review; for AI agents, a reviewer that did not see how the code was written).

R-027, R-057: the reviewer is a fresh session (different session number, started after the commit, no history of the work), read-only by its tool set, and asks "is it more complex than needed now". Product: `kapel-gate` `review.rs` (`not_fresh_reviewers_fail_in_order`, `verdict_needs_fresh_reviewer_and_goes_stale`), `reviewban.rs`. Build: merge refuses without a "pass" verdict on the same commit; the verdict file is written by the program (`bm verdict`). Status: **followed - checked**.

## 15. Testing practices

- **Mutation testing on changed lines** (Google, Petrovic et al., "Practical Mutation Testing at Scale": mutate only changed lines covered by tests, at most one mutant per line). R-056; `kapel-code` `mutants.rs` (`at_most_one_mutant_per_changed_covered_line_in_any_order`). Not called by the program, and the build gate runs no mutants. Status: **followed - not checked (logic only)**.
- **Result reuse by input fingerprint** (Bazel caches test results by the hash of inputs). R-055; `kapel-gate` `results.rs` (`second_decide_reuses_and_new_env_starts`, `no_result_is_not_cached`, `cancel_stale_returns_only_old_tip_runs`), used by the program. Build: gate results are stored by commit and the gate version. Status: **followed - checked**.
- **Flaky test detection** (a test that gives different results on the same code). Build gate: "one commit one outcome" (`test_gate_red_when_the_same_commit_flips`); product: `kapel-gate` `results.rs` `green_then_red_is_red_and_unstable`. Status: **followed - checked**.
- **Test selection with a safe fallback** (test impact analysis runs everything it cannot reason about). R-053; `kapel-gate` `selection.rs` (`empty_failed_uncertain_are_wider`), not called by the program; the build gate runs the whole workspace test suite every time. Status: **followed - not checked (logic only)**.
- **Test weakening detection** (Kapel's own rule, no external standard): R-054. Build gate: "tests not removed" step; product: `kapel-gate` `weaken.rs` (`unmarked_weakening_closes_gate_naming_tests`), used by the program. Counted under row 39.

## 16. Model Context Protocol (MCP) and JSON-RPC 2.0

What they are: MCP is the protocol through which an agent harness talks to tool servers; its messages are JSON-RPC 2.0.

Kapel serves its own tools (plan, task, result) to a Claude Code session through MCP messages carried in the session stream (`docs/claude-code-stream.md`; `kapel-sessions` `toolserver.rs`; tests `list_joins_all_sets_in_order`, `failed_call_is_marked_as_error`, `other_method_is_not_found` with code -32601 as JSON-RPC defines). Status: **followed - checked**, with two deviations:
- JSON-RPC 2.0 section 4.1: "The Server MUST NOT reply to a Notification." Kapel answers `notifications/initialized` with an empty result, because the Claude Code stream expects an answer to every control request that carries an MCP message (recorded in `docs/claude-code-stream.md` from a live check).
- MCP lifecycle, version negotiation (spec 2025-06-18): the server "MUST respond with the same version" if it supports it, "Otherwise ... another protocol version it supports". Kapel echoes whatever version the client sends without checking that it supports it (`initialize_echoes_protocol_version`).

## 17. Practices of process and planning (relied on)

- **Architecture decision records** (Michael Nygard, 2011: Title, Context, Decision, Status, Consequences). R-029: the stack choice records context, options, decision and consequences (`kapel-project` `stack.rs` `complete_record_with_two_or_three_options_has_no_problems`). Kapel adds options and drops status and title; `docs/requirements-decisions.md` is a running decision log, not one record per decision. Status: **relied on**.
- **Kanban: limit work in progress.** R-039 limits started units by device memory and processor, not by a fixed count. `kapel-plan` `tasks.rs` `limit_makes_extra_ready_units_wait_for_capacity`. Status: **relied on**.
- **Trunk-based development.** One main branch; each unit lives on a short branch `unit/U-NNN` and merges back through the queue. Branch lifetime is not measured. Status: **relied on**.
- **Vertical slicing** (INVEST, story splitting). R-036: vertical by default, horizontal only through a named contract or stub; `kapel-plan` `giveout.rs` `horizontal_with_contract_and_cleared_unclear_pass`, `each_condition_alone_is_refused`. The bootstrap give-out check does not check the kind of cut. Status: **relied on**.
- **Spec-driven order** (GitHub Spec Kit: principles, specification, plan, tasks; for an existing project, start with one bounded change). R-109 (template order), R-113 (first change limited). Status: **relied on**.

## 18. Characterization tests (gap)

What it is: Michael Feathers' practice of writing tests that pin the current behaviour of existing code before changing it.

R-111 (safety-net tests at hot spots before the first code change) and R-112 ("known red": the gate looks only at new failures) are based on it. A search of `crates/` and `plan/plan.toml` finds no code and no plan unit for R-111 or R-112. Status: **not followed / gap**.

## 19. Hard checks over text rules

What it is: a practice for agent work (in Anthropic's guidance on hooks versus instruction files, and in the owner's rules): what must always hold goes into a hook, script or check; text holds only what needs judgment.

R-085, R-087, R-094. The build: mechanical code rules live in `[workspace.lints]` and `clippy.toml` (`unsafe_code = "forbid"`, `unwrap_used`, `allow_attributes_without_reason`, ...), and the gate runs clippy with `-D warnings`; repository hygiene is the gate step "repository is clean" (`test_clean_flags_cyrillic_outside_locales`, `test_clean_flags_ipv4_but_not_loopback`, `test_clean_flags_forbidden_word_from_config`); every file is built (`test_undeclared_module_is_red`); the code map is checked (`codemap --check`). Product: `kapel-code` `ruleskeeper.rs` (`two_findings_and_a_check_are_accepted_once_per_name`). Status: **followed - checked**.

## Standards Kapel does not use

| Standard | What it is | Why it matters |
|---|---|---|
| ISO/IEC 25010:2023 | product quality model, nine characteristics | Kapel's requirements have no list of quality characteristics (performance, reliability, usability, safety); quality needs are scattered across functional requirements. |
| ISO/IEC/IEEE 29119 | software testing concepts, processes, documentation | No test plan or test documentation in its sense; tests exist only as code and gate steps. Only the part 1 abstract was read. |
| ISO/IEC/IEEE 15289 | content of life cycle information items | Not read (paid). Kapel's documents are not mapped to it. |
| ISO/IEC/IEEE 14764 and 42010 | software maintenance; architecture description | Not opened (the ISO site refused). R-030 asks for two structure diagrams, not an architecture description by 42010. |
| OWASP ASVS 5.0 | application security verification requirements by level | Kapel runs agent sessions, holds device access and talks over SSH; no security requirement set checks this. ASVS level 1 is the usual starting point. |
| OWASP SAMM, CMMI | maturity models for organizations | Assessment models for organizations; not useful for one owner, not used. |
| SPACE framework | dimensions of developer productivity | R-105 measures flow and cost, not satisfaction or collaboration; not used. |
| Conventional Commits 1.0.0, Keep a Changelog 1.1.0 | commit message format; changelog format | No changelog and no commit format rule; the bootstrap merge commit is `Merge U-NNN`. Commit history was not inspected for this document. |
| SBOM formats (SPDX, CycloneDX) | component lists of a release | No release artifacts yet (see SSDF PS.3.2). |
| OpenTelemetry export | traces and metrics in a standard wire format | The journal is Kapel's own format; external tools cannot read it directly. |

## Sources

Files in this repository: `docs/requirements.md`, `docs/requirements-decisions.md`, `docs/structure.md`, `docs/claude-code-stream.md`, `CLAUDE.md`, `Cargo.toml`, `clippy.toml`, `plan/plan.toml`, `tools/bm`, `tools/bmboot/*.py`, `tools/bmboot/tests/test_bootstrap.py`, `tools/req_check.py`, and the crates named above (headers, tests and their use by the program, found by searching the imports of `kapel`, `kapel-wire`, `kapel-core`, `kapel-pages`).

Earlier research of the owner (Russian notes, kept outside this repository): ISO/IEC/IEEE 29148:2018 read from the PDF (clauses 4-9, Annexes A-C); SLSA, SSDF, DORA, OpenTelemetry CI/CD and event sourcing on records; standards and frameworks (12207, 25010, 29119, SSDF, SLSA, ASVS, SAMM, DORA, SPACE, CMMI); CI/CD pipeline and merge queues; test waste; mutation testing; AI agent practices; change control; new and existing project onboarding.

Primary pages read for this document on 2026-12-03:
- https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-218.pdf (task statements PO.3.3, PO.5.1, PS.1.1, PS.2.1, PS.3.1, PS.3.2, PW.7.1, PW.7.2, PW.8.1, PW.8.2)
- https://semver.org/ (items 1-3, 6-9)
- https://www.rfc-editor.org/rfc/rfc3339 (section 5.6)
- https://www.jsonrpc.org/specification (section 4.1, error -32601)
- https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle (version negotiation)
- https://jsonlines.org/
- https://google.github.io/eng-practices/review/developer/small-cls.html
- https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions

Pages read in earlier research (2026-11-29 and 2026-11-30): https://slsa.dev/spec/v1.2/ , https://dora.dev/guides/dora-metrics-four-keys/ , https://services.google.com/fh/files/misc/2024_final_dora_report.pdf , https://bors.tech/essay/2017/02/02/pitch/ , https://zuul-ci.org/docs/zuul/latest/gating.html , https://docs.gitlab.com/ci/pipelines/merge_trains/ , https://arxiv.org/pdf/2102.11378 , https://bazel.build/remote/caching , https://kanbanguides.org/the-kanban-guide/2020.12 , https://trunkbaseddevelopment.com/ , https://github.com/github/spec-kit , https://www.infoq.com/news/2007/03/characterization-testing , https://committee.iso.org/standard/78176.html , https://committee.iso.org/standard/81291.html , https://asvs.owasp.org/ , https://owaspsamm.org/model/ , https://www.conventionalcommits.org/en/v1.0.0/ , https://keepachangelog.com/en/1.1.0/ .

Not verified: ISO/IEC/IEEE 29148 clause 6.6.1; the text of ISO 8601 and FIPS 180-4; the original "not rocket science" post (the server refused); the OpenTelemetry CI/CD status after 2026-11-29; whether the build's requirements baseline tag exists; whether the build's main branch is protected on the server.
