# Local data and history review

Two independent OpenAI sessions reviewed 3cfefa9..071467b using pinned Git objects. Hexe runs 7372 (Sol high) and 7371 (Sol xhigh) blocked acceptance. Follow-ups 7384 and 7385 checked the fixes. The last deep recheck cleared both remaining source findings in 6406ab2 and 118a52b.

| Finding | Correction |
| --- | --- |
| Windows builder warning | 6ec8c26 avoids an unused mutable binding. |
| Incomplete backup could occupy the final name | b98cd1d verifies a private staged copy before linking it. 6406ab2 opens the parent first and distinguishes a published copy whose directory sync failed. Migration halts without removing the copy. |
| Empty history reads could collect | 043d992 reads persisted samples only. Tests cover GET and HEAD. |
| Browser QA relied on a persistent token | 33468a4 exercises the prompt and redacts the response from diagnostics. |
| Another installer path could create history parents first | 5bfed56, d36a087 and 118a52b establish private history directories first. The service tests use overlapping destinations and a child process with umask 000. |

Native runs at 6ec8c26 exposed a Unix assertion on a pre-existing fixture directory, plus Windows path, file lifetime and credential checks. 5b86bd7 tests a new directory and closes the fixture before removal. Windows corrections have their own review. Source review alone does not establish runtime acceptance.
