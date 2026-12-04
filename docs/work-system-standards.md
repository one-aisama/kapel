# Standards and norms in the work system by which agents build projects in Kapel

What this is: which standards and norms the Kapel work system applies to a user's project that agents build (requirements, plan, units, gates, review, merge queue, journal, metrics, registering new and existing projects, release), so that the project comes out with high quality and is built without waste. It is not about the norms that Kapel's own code follows: that is the first document, `docs/standards.md`, which mixes the two; its verified facts are reused here.

Written 2026-12-03 on the owner's word (translated): "standards and norms by which Kapel itself is built matter little - what matters are the standards and norms in the system by which agents build in Kapel"; "this was planned from the start, but apparently it was lost along the way. Research it and create the documentation needed".

This document changes no requirement. The requirement texts below are drafts; the owner decides. New requirements have no numbers yet (`R-NEW-1` and so on).

How it was checked: the Kapel code was read in this session (read-only). "Wired" means the running program calls the function (crates `kapel`, `kapel-wire`, `kapel-core`, `kapel-pages`), checked by a search for calls. "Logic only" means the function has tests but the program does not call it. Own conclusions are marked "conclusion".

---

## 1. Where this was planned and how it got lost

### The owner's words (translated; place in the design notes)

- 2026-11-29, after the block diagram: "how professional teams organize their work when building software - which tools they use, which standards they follow, which techniques they use, how they control it".
- 2026-11-29, after the research: "as I understand it, every process has a standard, so nothing needs to be invented"; "draw the correct standardized process of one unit - this will be the unified build standard, applicable to all build units"; "how the system makes agents work by the standards - hooks, utilities and so on".
- 2026-11-29, on zones: "project creation and the spec ... these are units that surely also have their own system and standards".
- 2026-11-30, on production rules: "something may be outdated by the new standardization".
- 2026-11-30, three decisions: "our plan is not just a plan - the agent composes it according to standardization".
- 2026-11-30, on devices and the queue: "and for all these runs and so on there are probably standards and requirements already".
- 2026-12-03: "option B, and the standards probably need a discussion".

Conclusion: the idea was that the system Kapel gives a project holds standards itself, and the program makes the agents work by them.

### How it got lost (facts)

1. The research of 2026-11-29 (professional practices, standards) found the standards and concluded: "for one person with agents the useful ones are the DORA metrics as a way to observe, ASVS level 1 as a checklist, SSDF as a list of what not to forget, SLSA L1-L2 as a habit of recording build provenance".
2. The standards went into the shape of the process: the design frame "the path of one unit - a standard by the sources", and the frame "Project" and "Spec" by ISO 29148.
3. The content of the norms (security, test quality, traceability to tests, release) did not become requirements. In `docs/requirements.md` (R-001 to R-142) a standard is named once: ISO 29148 in R-025 (search for "standard", "ISO", "OWASP", "SSDF", "SLSA", "DORA" in `docs/requirements.md`, `docs/requirements-decisions.md`, `plan/plan.toml`). The words ASVS, SSDF, SLSA, SBOM do not occur in the requirements or the plan.
4. The first standards document (`docs/standards.md`, 2026-12-03) answered "which standards does the system follow" but mixed Kapel's own code with the system for projects.

Conclusion: the standards were taken as a model for the shape of the unit's path; the norms for the content of a project were not written down as requirements.

---

## 2. What the Kapel work system already gives a project (verified in code)

- **Steps of a new project** (R-109): description, principles, requirements, view confirmation, base version, stack, structure, skeleton, plan. `crates/kapel-project/src/template.rs`; checked by `crates/kapel/src/wire_steps.rs` - wired.
- **Form check of the project's requirements** (R-025): number, four fields, way to check, no vague words. `wire_steps.rs:76` and `:110` call `kapel_reqs::form::check` - wired. Limit: the list of "how" words is fixed to Rust and to Kapel's own stack - `crates/kapel-reqs/src/wording.rs:34` (`fn`, `struct`, `impl`, `crate`, `tokio`, `serde`, `cargo`, `ratatui`); the vague words are English only (`wording.rs:7`).
- **Skeleton before the first unit** (R-110): build, linter and tests must run green; `crates/kapel/src/wire_skeleton.rs`, `crates/kapel-wire/src/skeletongate.rs` - wired. There are no other required skeleton parts (secret search, dependency audit).
- **Fast checks** are declared by the project itself in `.kapel/project.toml`, table `[fast]` (`crates/kapel-project/src/fastchecks.rs:8`); the gate runs the project's steps, the system's checks and the unit's way of checking (`crates/kapel/src/gatejob.rs:16`, `:41`) - wired. There is no built-in set of required steps: whatever the project declares is what runs.
- **Unit to requirement link**: a unit is not given out without a parent requirement (`crates/kapel-plan/src/giveout.rs:76`, `:108`), called from `crates/kapel-wire/src/giveout.rs` - wired.
- **Unit size** (R-035) and **formatting switched off**: gate steps in `crates/kapel-wire/src/sizegate.rs` through `gatepath.rs` - wired.
- **Weakened tests and types** (R-054, R-052): `crates/kapel-wire/src/codegate.rs:26` - wired, but test signs exist only for Rust (`crates/kapel-code/src/testsigns.rs:1`: "signs of the tests in Rust source"), type signs only for `any` in TypeScript (`crates/kapel-code/src/types.rs`, `default_signs`). For a Python or Go project these checks catch nothing.
- **40 general code rules** (R-095): `templates/code-rules.json`, loaded by `crates/kapel-env/src/generalrules.rs` and fed into the executor's starting prompt (`crates/kapel/src/wire_rules.rs:45`, `serve.rs:239`) - wired. They are text, not checks. They cover error handling, one home for settings, input validation at the API boundary, authentication of every route, call logging, database migrations, no secrets in code, password hashing, parameterized SQL, CORS, login attempt limits, file uploads, SSRF, negative tests for sensitive changes, test shape.
- **Unit review by a fresh agent** (R-057): no write permission, freshness by the journal, the texts of parent requirements in the task. One question: "Is it more complex than needed now?", style not assessed (`crates/kapel-gate/src/review.rs:6`, `:10`). The reviewer's task has no question on security or on test adequacy.
- **Merge queue**: check on top of the fresh main branch, search for the guilty change by halving (`crates/kapel/src/redbisect.rs`, `fullrunner.rs`) - wired. The moving window (`crates/kapel-merge/src/window.rs`) and the ban on direct writes to main (`crates/kapel-merge/src/protect.rs`) - logic only.
- **Instability**: one input that gave both green and red is marked (`crates/kapel-gate/src/systemstore.rs:36`); a red snapshot that the guilty-change search cannot reproduce is recorded as `snapshot_unreproduced` (`fullrunner.rs:136`) - wired. There is no per-test record and no quarantine.
- **Mutants on changed lines** (R-056): `crates/kapel-code/src/mutants.rs` - logic only.
- **Test selection by change** (R-053): `crates/kapel/src/fastselect.rs` - declared, called nowhere.
- **Journal**: everything recorded (R-098), not changed (R-099), secrets replaced by a reference (`crates/kapel-journal/src/secrets.rs:1`) - wired.
- **Metrics** (R-105): 20 metrics, metrics page `crates/kapel-pages/src/metrics.rs` - wired.
- **Versions and release**: a number on a green snapshot (R-080), release to stable by the owner's word (R-081), rollback (R-082) - `crates/kapel-wire/src/versions.rs`, `versionanswer.rs`, `release.rs` - wired. Only the last part (patch) grows.
- **Merge commit**: `Merge U-NNN`, unsigned, without requirement numbers (`crates/kapel-wire/src/mergerun.rs:101`).
- **Registering an existing project** (R-111 safety-net tests, R-112 known red): no code (a search of `crates/` for "known red", "safety net", "hot spot" finds nothing).
- **A project's system can add its own checks to the gate**: a package element of kind Check, whose text is the command for the gate (`crates/kapel-wire/src/systemchecks.rs:24`). The mechanism exists; no built-in norm checks use it.

---

## 3. Summary table

"Wired" / "logic only" / "text" (a rule in the prompt, no check) / "no".

| No. | Norm | What it gives a project built by agents | In Kapel | Proposal (rank in section 5) |
|---|---|---|---|---|
| 1 | ISO/IEC/IEEE 29148:2018, requirement quality | unambiguous, verifiable requirements; the agent does not build the wrong thing | R-025: wired; word lists fixed to Rust and English | word lists as a project setting (11) |
| 2 | ISO/IEC/IEEE 29148, traceability to verification (6.5.2, RTM/VCRM) | shows which requirement nothing checks | up (unit to requirement): wired; down (requirement to tests): no | requirement-to-test table (3) |
| 3 | ISO/IEC 25010:2023, quality characteristics | performance, reliability, security etc. are not forgotten | no | characteristics list at the Requirements step (6) |
| 4 | ISO/IEC/IEEE 29119-4:2021, test design techniques | tests by boundaries and classes, not one happy case | no (test shape rule is text) | reviewer question on test adequacy (4) |
| 5 | Weakening of tests and types (Kapel's own rule) | the agent cannot turn the gate green by removing checks | wired, Rust and TypeScript only | signs for any stack (1) |
| 6 | Mutants on changed lines (Google) | measures whether tests catch faults | logic only | wire into the gate, a setting (7) |
| 7 | Unstable tests | red not caused by the code does not stall the queue | per whole input: wired; per test and quarantine: no | per-test record and quarantine (8) |
| 8 | NIST SSDF SP 800-218, PW.4.4, RV.1, dependency vulnerabilities | the agent does not pull in a package with a known hole | no | required skeleton part (2) |
| 9 | Secrets in code (SSDF PW.5.1) | a key does not reach git | text (`sec-secrets`); the journal masks its own secrets | secret search as a skeleton part (2) |
| 10 | SSDF PW.7.2, review against secure coding rules | holes and backdoors are seen before the merge | reviewer asks only about complexity | security questions for the reviewer (4) |
| 11 | OWASP ASVS 5.0 | a ready list; level 1 is within reach of one person | `sec-*` rules are close in meaning, not mapped to ASVS | ASVS level as a system setting (9) |
| 12 | SLSA 1.2, SBOM (SSDF PS.3.2), release hashes (PS.2.1) | users know what a release is made of and how it was built | no | on release to stable, a setting (10) |
| 13 | Semantic Versioning 2.0.0 | the number tells compatibility | patch only (R-080) | unit change kind to minor/major (10) |
| 14 | Keep a Changelog 1.1.0 | users see what changed | no | changelog from units (10) |
| 15 | Conventional Commits 1.0.0 | readable history, computable version | `Merge U-NNN` | trailers in the merge commit (12) |
| 16 | DORA, five metrics | throughput and stability of delivery are visible | 3 of 5, with own meanings | complete and align (5) |
| 17 | Small changes (Google, DORA) | less rework, easier review | wired (R-035) | - |
| 18 | Merge queue ("check before it lands") | main always builds | wired; window and branch protection logic only | wire (13) |
| 19 | Independent review | the agent does not check itself | wired (R-057) | wider questions (4) |
| 20 | Characterization tests (Feathers) | changing old code does not break it silently | R-111, R-112 written, no code | build them (13) |
| 21 | OpenTelemetry | the built program is observable in a standard way | text (`api-logging`, `err-context`) | setting, off by default (14) |
| 22 | ISO/IEC/IEEE 15288 / 12207 | life cycle process framework | R-109 is similar; not compared | a "nothing forgotten" list only (no requirement) |
| 23 | NIST AI RMF, ISO/IEC 42001, NIST SP 800-218A | AI risk management in an organization | no | not directly applicable to the build (4.12) |
| 24 | Norms profile of a system | shows which norms the system holds and by what | no | list of norms in the project's system (5) |

---

## 4. Per norm

### 4.1. ISO/IEC/IEEE 29148:2018 - requirements

What it is: the requirements engineering standard, read in full in earlier research. Each requirement shall be necessary, unambiguous, singular, verifiable and so on (5.2.5); the set shall be complete (no TBD) and consistent (5.2.6); the language avoids vague terms (5.2.7); the verification method is chosen when the requirement is written (6.5.2); traceability goes both ways, down to lower requirements, architecture, elements and verification, and up to parents and needs (pages 48-49); verification data is kept in an RTM or VCRM (6.5.2, page 52).

What it gives: an agent builds from text; it interprets a vague requirement its own way (the owner, translated: "the agent designed and built a trap for itself and for me"). Downward traceability shows which requirements nothing checks - what the agent forgot.

In Kapel: form - wired, but the "how" words are fixed to Rust and Kapel's stack and the vague words are English only; upward - wired; the unit's way of checking runs at the gate - wired (`gatejob.rs:16`); downward (requirement to the tests that check it) - no, nobody measures requirement coverage by tests; a new baseline on a change (R-028) and the impact estimate (R-046) - logic only (`kapel-reqs` `baseline.rs`, `impact.rs` are not called by the program).

Proposals: ranks 3 and 11.

### 4.2. ISO/IEC 25010:2023 - quality characteristics

What it is: the product quality model of nine characteristics. The publisher's preview was read: "The product quality model is composed of nine characteristics"; "This model can be used for requirements specification and evaluation"; its uses include "validating the comprehensiveness of requirements definition" and "identifying product and information system testing objectives". In the 2023 edition safety was added, usability and portability were replaced by interaction capability and flexibility; security is present. The full list of nine names is not visible in the preview read - the names functional suitability, performance efficiency, compatibility, reliability and maintainability were not verified against the source in this session.

What it gives: an agent writes requirements about functions and forgets speed, failures, accessibility, safety. The 25010 list is a "did we ask everything" checklist at the Requirements step.

In Kapel: no; the Requirements step checks the form only. Proposal: rank 6.

### 4.3. ISO/IEC/IEEE 29119-4:2021 - test design techniques

What it is: part 4 of the testing series. Abstract (IEC webstore): "This document defines test design techniques that can be used during the test design and implementation process"; edition 2.0, 2021-10-28. By the table of contents (found by search, the contents page itself not opened): 5.2.1 equivalence partitioning, 5.2.3 boundary value analysis, each technique with its coverage measure (section 6). The full text is paid, not read.

What it gives: agents often write one happy-path test. The techniques give the reviewer a language: "where are the boundary values, where is the invalid-input class".

In Kapel: rules `test-shape` and `sec-sensitive` (negative tests) - text. The reviewer does not ask about tests. Proposal: rank 4.

### 4.4. Test quality: weakening, mutants, instability

- **Weakened tests** (R-054) - wired, Rust signs only; weakened types (R-052) - TypeScript `any` only. Other stacks have no protection. Conclusion: this is the cheapest and most needed check for agents - agents turn the gate green by deleting or skipping a test (the reason R-054 was written). Proposal: rank 1.
- **Mutants on changed lines** (Petrovic et al., Google): mutate only changed covered lines, at most one mutant per line. R-056 - logic only. Proposal: rank 7.
- **Unstable tests**: definition "a test that exhibits both a passing and failing status across multiple test runs for the same commit" (Datadog documentation); Google: "Some teams rely on a tool to remove such flaky tests from presubmit temporarily". In Kapel: per whole gate input (wired); per test and with quarantine - no. Proposal: rank 8.

### 4.5. NIST SSDF, SP 800-218 (version 1.1, February 2022) - secure development

The PDF was read on 2026-12-03. The NIST page shows no newer revision (only SP 800-218A, a profile for AI model producers). Tasks that concern a project built by agents:
- PW.4.4: "Verify that acquired commercial, open-source, and all other third-party software components comply with the requirements ... throughout their life cycles"; example 2: "Build into the toolchain automatic detection of known vulnerabilities in software components".
- PW.5.1: "Follow all secure coding practices that are appropriate to the development languages and environment"; examples: validate inputs, "Avoid using unsafe functions", handle errors, provide logging.
- PW.7.2: "Perform the code review and/or code analysis based on the organization's secure coding standards, and record and triage all discovered issues"; example 2: "Use expert reviewers to check code for backdoors and other malicious content".
- PW.8.2: testing; example 3: "Incorporate tests for previously reported vulnerabilities into the project's test suite".
- PW.9.1: secure default settings.
- RV.1.1-RV.1.2: gather information on vulnerabilities in the software and its third-party parts; "Configure the toolchain to perform automated code analysis and testing on a regular or continuous basis for all supported releases".
- PS.2.1, PS.3.1, PS.3.2: release integrity data, release archive, provenance of components "e.g., in a software bill of materials [SBOM]".

What it gives: agents add dependencies easily and often; agent code is reviewed by an agent. An automatic dependency and secret check at the gate catches what neither the executor nor the reviewer will notice.

In Kapel: `sec-*` rules - text; no dependency vulnerability audit, no secret search in code, no security question for the reviewer; the journal masks its known secrets (R-102) - that concerns the journal, not the project's code. Proposals: ranks 2, 4, 10.

### 4.6. OWASP ASVS 5.0.0 (30 May 2025)

What it is: a list of application security verification requirements in three levels; level 1 is about 20% of the requirements; "an early-stage startup ... may decide to focus on Level 1" (earlier research; the main page was read again on 2026-12-03, version and date confirmed).

What it gives: a ready list instead of a home-made one; the level is chosen by data risk.

In Kapel: 15 `sec-*` and `api-*` general rules are close to ASVS in meaning but not mapped to ASVS chapters (not checked). Proposal: rank 9.

### 4.7. Release: SemVer, changelog, SBOM, SLSA

- **Semantic Versioning 2.0.0**: items 2-3 Kapel holds (the number grows, a release is not changed); items 1 and 6-8 (public API, minor and major by the kind of change) - no: R-080 raises only patch.
- **Conventional Commits 1.0.0**: "a commit of the type fix patches a bug ... correlates with PATCH", "feat ... MINOR", `BREAKING CHANGE` - MAJOR (read 2026-12-03).
- **Keep a Changelog 1.1.0**: "A changelog is a file which contains a curated, chronologically ordered list of notable changes for each version"; groups Added, Changed, Deprecated, Removed, Fixed, Security; "Using commit log diffs as changelogs is a bad idea" (read 2026-12-03).
- **SLSA 1.2**, build track, status Approved: "Build L1: Package has provenance showing how it was built" (read 2026-12-03).
- **SBOM**: SSDF PS.3.2. The US minimum elements for an SBOM were updated in 2026 (found by search, the document not read).

What it gives: users of a product built by agents see what changed and whether it is compatible; when a library has a vulnerability it is visible whether a version is affected.

In Kapel: patch number, release by the owner's word, rollback - wired; nothing else. Proposal: rank 10.

### 4.8. DORA delivery metrics

dora.dev (read 2026-12-03): five metrics - change lead time, deployment frequency, failed deployment recovery time (throughput); change fail rate, deployment rework rate (instability). DORA 2024 report: more AI use is associated with an estimated 7.2% drop in stability; the authors' hypothesis is that changes got larger; the basis is "small batch sizes and robust testing mechanisms".

In Kapel (`crates/kapel-metrics/src/catalogue.rs`): `failed_release_share` (releases judged bad and rolled back - close to change fail rate), `recovery_time` (from red main to the next green - DORA measures from a failed deployment), `rework_share` (units that returned to running - DORA counts unplanned deployments after an incident). Lead time and deployment frequency are absent. Proposal: rank 5.

### 4.9. Small changes, merge queue, independent review

- Small changes: Google review guide ("100 lines is usually a reasonable size") and DORA. Kapel: R-035, 100 lines by default - wired.
- Merge queue (bors, GitHub merge queue, GitLab merge trains, Zuul): wired; window R-074 and protection R-077 - logic only.
- Independent review: wired (R-057), but with one question, about complexity.

### 4.10. Commit format

The merge commit is `Merge U-NNN`; executor commits are free-form. The requirement number is not in the git history - traceability lives only in the Kapel journal. Conclusion: when the project leaves Kapel (or other people read git), the link "code to requirement" is lost. Proposal: rank 12.

### 4.11. Observability of the built program (OpenTelemetry)

The OpenTelemetry semantic conventions for CI/CD have the status "Release Candidate" (page read 2026-12-03). For the built program itself Kapel gives only text: `api-logging` (caller, outcome, duration) and `err-context`. Conclusion: it does not fit every project (a script, a desktop program), so it is a setting, off by default. Rank 14.

### 4.12. Life cycle and AI norms - honestly

- **ISO/IEC/IEEE 15288 and 12207** (12207:2017 is superseded by the 2026 edition per the IEEE page, earlier research): a process framework; the R-109 steps are similar in meaning, not compared clause by clause. Conclusion: no requirement needed; useful as a "nothing forgotten" list when the template is revised.
- **NIST AI RMF 1.0**: "intended for voluntary use", functions Govern, Map, Measure, Manage; being revised (NIST page, 2026-12-03). It manages risks of AI systems in an organization.
- **ISO/IEC 42001** (AI management system; per a BSI summary the 2026 edition replaced 2023 without changes to requirements - found by search, not read): requirements for an organization's AI management system.
- **NIST SP 800-218A** (July 2024): by its abstract, "specific to AI model development", for "the producers of AI models, the producers of AI systems that use those models, and the acquirers of those AI systems". The abstract says nothing about teams that write code with AI.

Conclusion: these three are about how an organization governs AI it makes or buys; they do not apply directly to "agents build an ordinary program". One idea is useful and Kapel already holds it: record which model and which harness did each action (R-100: "harness with version, model"). No separate requirement is proposed.

---

## 5. Proposals by rank

The rank is by value for quality and for avoiding waste in agent builds. "On by default" - applies in every project; a project may switch it off only by a settings record with a reason (R-106). "Setting" - chosen by the project's system.

### Rank 1. Weakening of tests and types for any stack. On by default

Why first: the check is already wired into the gate but is silent for a project that is not Rust or TypeScript. An agent that cannot get green most often touches the tests.

```
### R-NEW-1 Signs of weakening for the project's stack
- What: the signs of skipped, deleted and weakened tests (R-054) and of weakened types (R-052) are part of the project's system for each language of its stack; the Skeleton step does not pass while a language of the chosen stack has no test signs; a language without type signs is named in the project card as "types not checked".
- Check: test: a Python project with test signs; an edit that adds a skip mark to a test and deletes an assertion - the gate is red naming both; a stack language without test signs - the Skeleton step is refused with the language named.
- Source: R-052, R-054; this document, section 4.4 (signs exist only for Rust tests and TypeScript `any`)
- Origin: derived
```

### Rank 2. Security in the skeleton: dependency vulnerabilities and secrets. On by default

```
### R-NEW-2 Security steps of the skeleton
- What: besides build, linter and tests (R-110), the project skeleton has two more parts: an audit of dependencies for known vulnerabilities and a search for secrets in the change; both run in the gate of every unit; a part may be switched off only by a settings record with a reason (R-106); a found secret or a known vulnerability above the project's threshold closes the gate and names the file or the package.
- Check: test: a unit adds a dependency with a known vulnerability from a test advisory list - the gate is red naming the package; a unit adds a line with a test secret - the gate is red naming the file and line, and the secret value is absent from the journal (R-102); with the part switched off by a settings record the gate is green and the card shows "dependency audit off" with the reason.
- Source: NIST SP 800-218, PW.4.4 (example 2), PW.5.1, RV.1.2; general rule sec-secrets; this document, section 4.5
- Origin: derived
```

### Rank 3. Requirement to test traceability. On by default

```
### R-NEW-3 Requirement to test traceability
- What: each test that checks a requirement carries the requirement's number in a way the project's system declares; Kapel builds from the code of the main branch a table "requirement to tests" and shows the requirements of the baseline version that no test names; this share is a metric; a unit whose plan item's requirement has a "test" way of checking adds or changes at least one test naming that requirement.
- Check: test: a project with 3 requirements and tests naming two of them - the table lists the tests of two and names the third as unchecked; the metric is 1 of 3; a unit linked to a "test" requirement without a test naming it is red at the gate.
- Source: ISO/IEC/IEEE 29148:2018, 6.5.2 (RTM, VCRM) and traceability in 6.4.3; R-025, R-037; this document, section 4.1
- Origin: derived
```

### Rank 4. Reviewer questions: security and test adequacy. On by default

```
### R-NEW-4 What the unit reviewer is asked
- What: besides "is it more complex than needed now" (R-057), the reviewer's task asks: does the change break a security rule of the project's code rules (rules of class "security"), does it contain hidden behaviour not named by the task, and do its tests cover the boundary values and the invalid inputs of the requirement; each finding names a rule or a requirement; style is still not assessed.
- Check: test: the reviewer's task text contains the three questions and the texts of the project's security rules; a sample unit that joins input into an SQL text gets a "fail" naming the rule sec-sql; a unit with only a valid-input test for a requirement with a range gets a finding naming the requirement.
- Source: NIST SP 800-218, PW.7.2 (examples 1 and 2); ISO/IEC/IEEE 29119-4:2021, 5.2.1 and 5.2.3 (equivalence partitioning, boundary value analysis); this document, sections 4.3 and 4.5
- Origin: derived
```

### Rank 5. The norms profile of a system and DORA metrics. On by default

This is what the owner asked for: the system by which agents build names its own standards, and it is visible what holds each one.

```
### R-NEW-5 The norms profile of a system
- What: a project's system lists the norms it applies (name, version, part); each norm points to the checks, guards or rules that hold it, or is marked "text only"; the project page shows the list with this mark.
- Check: inspection: the default system lists at least the norms of R-NEW-1 to R-NEW-4 with their checks; a norm without a check or rule is shown "text only"; switching a check off changes the mark of its norm.
- Source: owner's words 2026-11-29 (design notes, section 0: "how the system makes agents work by the standards"); R-084; this document, section 1
- Origin: owner's view
```

```
### R-NEW-6 Delivery metrics by DORA names
- What: the set of metrics (R-105) adds the time from a unit's first commit to the release of its version in each channel and the number of releases per period; the metrics that carry a DORA name use the DORA definition or carry a different name.
- Check: test: a sample journal with 2 units released in versions at known times - lead time and release frequency match the reference; the metric definitions name the DORA definition they follow or state that they differ.
- Source: dora.dev, five metrics; R-105; this document, section 4.8
- Origin: derived
```

### Rank 6. Quality characteristics at the Requirements step. On by default for a new project

```
### R-NEW-7 Quality characteristics in the requirements
- What: for a new project the Requirements step passes only when each of the nine product quality characteristics of ISO/IEC 25010 has at least one requirement or a line "not relevant" with a reason; for an existing project this list is filled at the recovery of requirements (R-111) with the mark "gap" where nothing is known.
- Check: test: a requirements file without a performance requirement and without a "not relevant" line - the step is refused naming the characteristic; with the line - it passes.
- Source: ISO/IEC 25010:2023, clause 1 ("validating the comprehensiveness of requirements definition"); R-109; this document, section 4.2
- Origin: derived
```

### Rank 7. Mutants at the gate. A setting (on by default for security-sensitive paths)

The R-056 logic exists; it needs a call. Conclusion: runs cost more, so it is a setting; by default for units touching authentication, cryptography or permissions (the condition of rule `sec-sensitive`).

```
### R-NEW-8 Mutants at the gate
- What: the project's system sets which units get mutants on changed lines (R-056): none, units that touch the paths of security-sensitive code named in the system, or all; a surviving mutant is a gate finding with the line; by default units on security-sensitive paths get mutants.
- Check: test: a unit on a sensitive path with a test that does not check the result - a surviving mutant closes the gate naming the line; the same unit outside the sensitive paths with the default setting gets no mutant run.
- Source: R-056; Petrovic et al., Practical Mutation Testing at Scale; general rule sec-sensitive; this document, section 4.4
- Origin: derived
```

### Rank 8. Unstable tests one by one, with quarantine. On by default

```
### R-NEW-9 Unstable tests one by one
- What: Kapel records which test gave two outcomes on the same input; such a test is put out of the gate only together with a plan item to fix it (parent: this requirement); the number of tests out of the gate is a metric and is shown on the project page.
- Check: test: a test that passes and fails on the same commit - it is marked unstable by name; it is out of the gate and a plan item exists; a test out of the gate without a plan item is refused.
- Source: Google SWE book, chapter on CI (flaky tests removed from presubmit temporarily); R-064
- Origin: derived
```

### Rank 9. ASVS level as a system setting. Level 1 by default for projects with a network or user data

```
### R-NEW-10 Application security level
- What: a project that serves a network or stores user data chooses an OWASP ASVS level at the Principles step (by default level 1); the security code rules of the project are linked to the ASVS requirements of this level; ASVS requirements of the level that have no rule or check are listed as gaps in the norms profile (R-NEW-5).
- Check: inspection: a sample web project has the level recorded at the Principles step; the list of level 1 requirements without a rule or check is visible.
- Source: OWASP ASVS 5.0.0; this document, section 4.6
- Origin: derived
```

### Rank 10. Release: SemVer, changelog, SBOM and provenance

SemVer and changelog - on by default; SBOM, hashes and provenance - a setting, on by default for a release to the stable channel.

```
### R-NEW-11 Kind of change and the version number
- What: each unit carries a kind of change - fix, feature, breaking - and a line for the list of changes when users see the change; the version of a snapshot raises major, minor or patch by the highest kind among its units; the list of changes per version is built from these lines, grouped as Added, Changed, Deprecated, Removed, Fixed, Security.
- Check: test: a snapshot with a "fix" and a "feature" unit after 1.2.3 gets 1.3.0; with a "breaking" unit 2.0.0; the list of changes of 1.3.0 has both lines in their groups.
- Source: Semantic Versioning 2.0.0, items 6-8; Conventional Commits 1.0.0; Keep a Changelog 1.1.0; R-080
- Origin: derived
```

```
### R-NEW-12 What a release to the stable channel carries
- What: a version released to the stable channel carries a list of its components (SBOM in a standard format), hashes of the released files and a record of how it was built (commit, environment package version, commands); these files are kept with the version; the setting can switch them off for a project without users.
- Check: test: release a version; the version page has the SBOM, the hashes and the build record; the hash of the released file matches; with the setting off the release goes without them and the card says so.
- Source: NIST SP 800-218, PS.2.1, PS.3.1, PS.3.2; SLSA 1.2, Build L1; this document, section 4.7
- Origin: derived
```

### Rank 11. Requirement form check for the project's language and stack. On by default

```
### R-NEW-13 Wording lists of the project
- What: the list of vague words and the list of code words that must not stand in "What" (R-025) belong to the project's system and follow the language of its requirements and its stack; the default lists are those of the chosen language.
- Check: test: a project with requirements in another language and a Python stack; a vague word of that language and the word of a Python library in "What" are findings.
- Source: R-025; ISO/IEC/IEEE 29148:2018, 5.2.7; this document, section 2 (the lists are fixed to English and to the Kapel stack)
- Origin: derived
```

### Rank 12. Unit and requirement numbers in the commit. On by default

```
### R-NEW-14 Unit and requirement in the history
- What: the merge commit of a unit names the unit, its plan item, its requirements and its kind of change in fixed trailer lines, so the history of the repository keeps the link without Kapel.
- Check: test: merge a unit linked to two requirements; the merge commit has the trailer lines with the unit, the item, both requirements and the kind.
- Source: Conventional Commits 1.0.0 (footers); ISO/IEC/IEEE 29148:2018, traceability; this document, section 4.10
- Origin: derived
```

### Rank 13. Build what is already written (no new requirements)

Requirements exist, but there is no code on the working path: R-111 and R-112 (safety-net tests and known red for an existing project), R-077 (ban on direct writes to main - logic only), R-074 (queue window - logic only), R-053 (test selection - declared, not called), R-028 and R-046 (new baseline and impact estimate on a requirement change - logic only). Conclusion: for existing projects R-111 and R-112 are as valuable as ranks 1-3; R-111 to R-114 are listed by the review as candidates for "later" - the owner decides.

### Rank 14. OpenTelemetry for the built program. A setting, off by default

```
### R-NEW-15 Observability format of the built program
- What: a project's system may require that the built program writes traces, metrics and logs by OpenTelemetry conventions; when set, the skeleton has a check that a sample run produces them.
- Check: test: with the setting on, a skeleton without telemetry output fails the check; with it off the check is absent.
- Source: OpenTelemetry semantic conventions; general rules api-logging, err-context; this document, section 4.11
- Origin: derived
```

---

## 6. Not verified

- The full list of the nine ISO/IEC 25010:2023 characteristics: only safety, interaction capability, flexibility and security are visible in the preview; the other five names were not verified against the source in this session.
- The text of ISO/IEC/IEEE 29119-4 was not read (paid); clauses 5.2.1 and 5.2.3 are from a table of contents found by search.
- The mapping of the `sec-*` rules to OWASP ASVS chapters was not done.
- The contents of the 2026 US SBOM minimum elements and of ISO/IEC 42001 were not read (search summaries only).
- The OpenTelemetry CI/CD attribute names - the page did not give them.
- Whether the default package reaches the gate as commands: `crates/kapel/src/wire_register.rs:10` makes each general rule an element of kind Check with the rule's sentence as its text, and the gate reads the text of a Check element as a command (`crates/kapel-wire/src/systemchecks.rs:24`), but only for the system the unit was given out under. Whether the default package gets there was not checked. If it does, the gate would try to run a rule's sentence as a command.
- Whether a newer SSDF (1.2) exists - the NIST page does not show one; other sources were not checked.
- ISO 29148 clause 6.6.1 was not read.

## 7. Sources

Kapel code and documents (read-only): `docs/requirements.md`, `docs/requirements-decisions.md`, `docs/structure.md`, `templates/code-rules.json`, `plan/plan.toml`, and the crate files named in sections 2 and 4.

Design notes and earlier research (the owner's words; professional practices: pipeline, mutation, standards, observation; ISO 29148 concepts, processes, change).

Primary sources opened on 2026-12-03:
- https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-218.pdf (PO.1.1, PW.1.1, PW.4.4, PW.5.1, PW.6.1, PW.7.1, PW.7.2, PW.8.2, PW.9.1, RV.1.1, RV.1.2, RV.3.3, PS.3.2)
- https://csrc.nist.gov/pubs/sp/800/218/final ; https://csrc.nist.gov/pubs/sp/800/218/a/final
- https://dora.dev/guides/dora-metrics/
- https://asvs.owasp.org/
- https://slsa.dev/spec/v1.2/build-track-basics
- https://www.conventionalcommits.org/en/v1.0.0/
- https://keepachangelog.com/en/1.1.0/
- https://webstore.iec.ch/publication/71836 (ISO/IEC/IEEE 29119-4:2021, abstract)
- https://assets.vde-verlag.de/iec-normen/preview-pdf/info_isoiec25010%7Bed2.0%7Den.pdf (ISO/IEC 25010:2023 preview)
- https://www.nist.gov/itl/ai-risk-management-framework
- https://opentelemetry.io/docs/specs/semconv/cicd/

Found by search, pages not read: the 29119-4 table of contents (https://www.vde-verlag.de/iec-normen/preview-pdf/info_isoiecieee29119-4{ed2.0}en.pdf), ISO/IEC 42001 (https://webstore.iec.ch/publication/90574, a BSI summary), the 2026 SBOM minimum elements (https://www.cisa.gov/resources-tools/resources/2025-minimum-elements-software-bill-materials-sbom).

From earlier research (read 2026-11-29 and 2026-11-30): https://semver.org/ , https://services.google.com/fh/files/misc/2024_final_dora_report.pdf , https://google.github.io/eng-practices/review/developer/small-cls.html , https://abseil.io/resources/swe-book/html/ch23.html , https://docs.datadoghq.com/tests/flaky_tests/ , https://arxiv.org/pdf/2102.11378 .

---

## 8. The default system: norms, elements and settings

Added 2026-12-03 after the drafts of section 5 were approved. The engine mechanisms are R-143 to R-154 and name no standard; what the default system carries is R-155 to R-161. The notes above stay as the research record: where they say that a draft has no number or changes no requirement, this section supersedes them.

### Drafts and their requirements

| Draft | Engine requirement (mechanism) | Default system requirement (content) |
|---|---|---|
| R-NEW-1 | R-146 | R-157 |
| R-NEW-2 | R-145 | R-158 |
| R-NEW-3 | R-149 | R-156 |
| R-NEW-4 | R-147 | R-157, R-158 |
| R-NEW-5 | R-143 | R-155 |
| R-NEW-6 | R-153 | R-161 |
| R-NEW-7 | R-148 | R-156 |
| R-NEW-8 | R-154 | R-157 |
| R-NEW-9 | R-150 | R-157 |
| R-NEW-10 | R-143, R-144 | R-158 |
| R-NEW-11 | R-151 | R-159 |
| R-NEW-12 | R-152 | R-159 |
| R-NEW-13 | R-146 | R-156 |
| R-NEW-14 | R-151 | R-159 |
| R-NEW-15 | R-145 | R-160 |

Base mechanisms built first: a rule is not a check (R-145), settings declared by a system (R-144), norms of a system (R-143). A defect they remove: the default package records each of the 40 general code rules as an element of kind Check whose text is a sentence, not a command (`crates/kapel/src/wire_register.rs`); a system built from that package would run the sentence as a command at the gate.

### Norms and what holds them

| Norm (standard, clause) | What the default system supplies | Element | Setting: values; default; class | Requirement |
|---|---|---|---|---|
| ISO/IEC 25010:2023, clause 1 | nine characteristics as topics of the Requirements step | check of the step | req_characteristics: off, on; on for a new project, gaps for an existing one; quality | R-156 |
| ISO/IEC/IEEE 29148:2018, 5.2.7 | vague words and words that say how, English and Russian (the Russian lists live under `locales/`), per stack | signs | req_wording_language; language of the requirements; quality | R-156 |
| ISO/IEC/IEEE 29148:2018, 6.5.2 (RTM, VCRM) | requirement mark in tests, table, metric | check | req_traceability: off, report, gate; gate (new), report (existing); quality | R-156 |
| Kapel's own rule against turning a gate green (R-052, R-054) | signs of weakened tests and types for Rust, TypeScript, Python | signs, check | weakening_check: off, on; on; quality | R-157 |
| Petrovic et al., mutants on changed lines; rule sec-sensitive | mutants on sensitive paths | check | mutants: none, sensitive_paths, all; sensitive_paths; quality | R-157 |
| Software Engineering at Google, chapter 23 (flaky tests) | quarantine with a plan item | check | flaky_quarantine: off, on; on; quality | R-157 |
| ISO/IEC/IEEE 29119-4:2021, 5.2.1, 5.2.3 | reviewer question on boundary values and invalid inputs | reviewer question | review_tests_question: off, on; on; quality | R-157 |
| WCAG 2.2 (rule ui-access); tool not chosen | accessibility check for projects with a user interface | check or rule | ui_accessibility: off, text, check; check; quality | R-157 |
| NIST SP 800-218, PW.4.4 example 2, RV.1.2 | dependency vulnerability audit; a new dependency must exist and not be too new (own conclusion, no source) | check (skeleton, gate) | dependency_audit: off, high, any; high; security | R-158 |
| NIST SP 800-218, PW.5.1; rule sec-secrets | secret search in the change | check (skeleton, gate) | secret_search: off, on; on; security | R-158 |
| NIST SP 800-218, PW.7.2 examples 1, 2 | reviewer questions on security rules and hidden behaviour | reviewer question | review_security_questions: off, on; on; security | R-158 |
| NIST SP 800-218, PW.7.2 (code analysis) | static security analysis per stack | check (gate) | static_analysis: off, on; on; security | R-158 |
| OWASP ASVS 5.0.0, level 1 | sec and api rules linked to the level, gaps listed; the mapping itself is separate work, not done | rules, gaps | asvs_level: none, 1, 2, 3; 1 with a network or user data, else none; security | R-158 |
| GDPR principles, ISO/IEC 27701 (texts not read) | requirements topic and rules on personal data | rule, topic | personal_data: none, on; on with data of people; security | R-158 |
| OWASP list for LLM applications (not read) | rules and a reviewer question for products that call models | rule, reviewer question | llm_app: off, on; off; security | R-158 |
| SPDX licence identifiers (own conclusion) | licence check against the allowed list | check (gate, release) | licence_check: off, report, gate; report; quality | R-158 |
| Prompt injection (own conclusion) | rule: text from dependencies, tasks and pages is data | rule | none | R-158 |
| Semantic Versioning 2.0.0, items 6-8 | version number by kind of change | engine rule | version_rule: patch_only, semver; semver; quality | R-159 |
| Keep a Changelog 1.1.0 | groups Added, Changed, Deprecated, Removed, Fixed, Security | template | changelog: off, on; on; quality | R-159 |
| Conventional Commits 1.0.0 (footers); ISO/IEC/IEEE 29148 traceability | trailer lines of the merge commit: unit, item, requirements, kind | template | commit_trailers: off, on; on; quality | R-159 |
| NIST SP 800-218, PS.2.1, PS.3.1, PS.3.2; SLSA 1.2 Build L1 | SBOM per stack, hashes, build record | check (release) | release_files: off, stable, all; stable; quality | R-159 |
| Reproducible build (own conclusion) | committed lock file, strict build | rule, check | locked_build: off, on; on; quality | R-159 |
| OpenTelemetry semantic conventions; rules api-logging, err-context | optional skeleton part | check (skeleton), rules | telemetry_skeleton: off, on; off; quality | R-160 |
| DORA, five metrics | correspondence of Kapel metrics in the norms list | text | none (metrics stop nothing) | R-161 |
| Decision records (rule design-decision) | template and place | template | none | R-161 |
| ISO/IEC 25010:2023, performance efficiency | sample performance requirement with its test | template | none | R-161 |

The nine characteristics of ISO/IEC 25010:2023, checked 2026-12-03 against the public list at iso25000.com (the page does not name the edition; the list holds the characteristics the publisher's preview gives for 2023): functional suitability, performance efficiency, compatibility, interaction capability, reliability, security, maintainability, flexibility, safety.
