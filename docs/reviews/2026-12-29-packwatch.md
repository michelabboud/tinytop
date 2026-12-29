# PackWatch development review, December 29

**CONFIRMED** · The following issues were reproduced or validated in source and corrected during development.

| Finding | Resolution and evidence |
| --- | --- |
| Interruption between changing trust and saving health state could leave old observations visible. | Serialized reconciliation and repeatable revocation repair interrupted updates. The peer reviewer cleared the correction at tree `4d5963a`. |
| A corrected wall clock could extend delivery leases or change the apparent freshness of observations. A stalled process could keep its lock. | Use a monotonic retry clock, bounded restart deadlines, a challenge from the reader and expiry before acknowledgement. Store review cleared tree `59e2cc6`. A paused disposable runner showed stale status while holding its lock. |
| A fresh install returned a default configuration that the dashboard interpreted as configured. | Exercise the actual default-shaped response. The regression failed first and passed after correction. Mechanical review cleared tree `0e1b966`. |
| The settings panel overflowed on a narrow screen. | Allow grid columns to shrink and footer controls to wrap. A browser at 390 CSS pixels showed a 316-pixel panel without horizontal overflow. |
| Slow writes could allow two queued successes to clear an incident after expiry. | The failing test reported healthy with two successes and no incident. Check deadlines after acquiring the write transaction. Both database paths now keep the incident open, mark the sample stale and leave the opening as the only notification. Deep review cleared tree `e46e839`. |
| The rollback assertion compared display age across a second boundary. | Exclude computed age from the test comparison while retaining stored observation time and full event and outbox history. |

**UNVERIFIED** · These are source reviews and focused drills. The [qualification record](../reports/packwatch-qualification.md) tracks release coverage separately. The independent reviewers inspected frozen Git objects. The integration owner ran the commands and platform drills.

## Independent integration review

Two independent high-depth reviewers held tree `29cb7a4`. Both identified the opening label and peer report age. One also identified delayed expiry during peer requests, a crash window when publishing a new identity and missing Windows access checks. These findings were confirmed.

- Render the actual `opened` transition. The previous implementation failed the updated browser fixture.
- Keep peer expiry active throughout a pending request. Store sample time separately from transition and retry time. Preserve it on expiry.
- Recover an interrupted initial identity publication only when the temporary name and file identity match. Reject unknown or additional links.
- Create Windows health directories with inheritable owner-only access. Reject shared directories, databases and sidecars while preserving their bytes and existing access lists.
- Expose per-check overrides, explicit privacy controls, startup coverage, failure zones and incident delivery outcomes.

One reviewer cleared `76954ca`. The other found that the very first stale sample could still show age zero. Both stale paths now use the conservative peer age estimate. The second reviewer cleared that correction in `4737ec1`. These verdicts cover the implementation source. Release acceptance remains separate.
