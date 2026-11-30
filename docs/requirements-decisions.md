# Center's decisions on the requirements (2026-11-30)

The requirements were written the way Build Manager is meant to work (frame 7): an agent writes, a script `tools/req_check.py` checks the form, and a fresh agent reviews. The review went three rounds, which is the limit. After the third round the analysis was done by the center. Technical forks are decided by the center, under the owner's rule "technical forks are decided by the center". Questions of the owner's view are left to the owner with the mark "unclear — question to the owner".

## After the second round (applied in the third)

- **D1. R-006, session permissions.** The program answers by the system's rules:
  - allowed: "yes";
  - forbidden: "no";
  - no rule fits: "no" with a journal entry, and a signal to the center to add a rule;
  - an "ask" rule of class "security": an inbox item for the owner.
  
  An executor's question goes to the center. The center's question goes to the owner as an inbox item "center's question". The session does not answer its own request.
- **D2. R-017:** added the inbox item kinds "permission request of class "security"" and "center's question".
- **D3. R-049:**
  - a snapshot is taken after a merge, when the full run is free; merges that arrive during a run accumulate;
  - a wave is started and ended by the center with a record;
  - a short run is one that by past runs takes no more than 2 minutes; this number is a setting.
- **D4. R-037:** "own base" is the tip of the main branch from which a unit starts, with all its dependencies done. The give-out conditions are listed in full.
- **D5. R-040:** plan item statuses: rough, detailed, in progress, done, dropped, postponed.
- **D6. R-045:** dropping, overriding or postponing a plan item that carries the owner's view is done only by their word. A technical item is changed by the center with a reason.
- **D7. R-013:** a project has one system, and the variant is given out by role, "orchestrator" or "executor". The system is an environment package plus a plan template. This is the center's definition.
- **D8. R-051:** the mark "small obvious" is set by the center; the program checks the numbers: up to 30 lines, one file, a way of checking exists.
- **D9. R-088:** the class of a guard or check, "security" or "quality", is set by the center. Changing "security" to "quality" is possible only by the owner's word.
- **D10:**
  - R-091: the parent of a "make into a script" item is an environment rule;
  - R-112: the parent of items fixing known red is R-112 itself.
- **D11. R-105:** added the metric "share of "did not help"".
- **D12. R-018, reasons to call the owner:**
  - how the product is built, including unclear view and stack;
  - money;
  - risk to data or security;
  - release to users (5.7).
- **D13. R-048:** failures are counted as a sum across all gates, without the word "in a row".
- **D14. R-053:** if the test selection is empty, ended with an error, or marked itself unsure, a wider set is taken.
- **D15-D20.** Small items:
  - origin marks;
  - rules have one home;
  - a "fresh" reviewer is checked by the journal;
  - numbers replaced by references to settings;
  - the owner's quotes are verbatim;
  - "owner" and "users" are kept apart.
- **D21. Questions to the owner:**
  - R-080: what "version in the channel" means;
  - R-107: the project tree and documentation;
  - R-082: who declares a version bad;
  - R-116: until there is experience with a broken connection.
- **D22.** The base version is the git tag `requirements-vN`.

## After the third round (the center, by itself)

- **R-051.** The fork "obvious and small?" applies only to a change that did not come from the Spec: a defect, a line's finding, an owner's remark. A unit cut in the Spec does not go through it. This is frame 5, the arrow "Spec -> change".
- **R-078.** The check is aligned with R-049: three merges during a full run give one next run on a snapshot.
- **R-037.** The eighth give-out condition is that the plan item has no "unclear" mark (R-024).
- **R-013.** The definition of the system is marked as the center's definition.
- **R-020.** The list of kinds of the owner's word is complete, 10 in all.
- **R-006 and R-088:**
  - a "forbid" rule of class "security" answers "no" by itself; only an "ask" rule goes to the owner;
  - a rule about secrets, data deletion, outbound network or access rights is assigned by the program itself to class "security", and the center cannot set it to "quality". This closes the risk that the center bypasses the owner.
- **R-049.** A rolled-back unit counts as final for a wave. A run with no past runs counts as long.
- **R-004 and TUI.** The system is not chosen when a session is created; it is taken from the project, as a role variant.

The base version of the requirements is the tag `requirements-v1`.
