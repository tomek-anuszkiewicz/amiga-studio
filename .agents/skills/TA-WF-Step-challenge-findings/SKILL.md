---
name: TA-WF-Step-challenge-findings
description: Independently assess selected review findings and explain whether each is supported, without repairs.
---

# Challenge the selected findings

Apply the [result contract](../../references/workflow-contract.md).
The caller supplies the selected findings, source locations, cited criteria and
the sources or check results that bear on the findings.

In a fresh context, check each claim against the source and the shared
[criteria for reporting findings](../../references/review-common.md#which-findings-to-report).
For a source claim, trace a supported action or approved requirement to the
relevant code and explain the consequence. For a claim about a run, inspect
the command, inputs and output. Say which conditions a probe supplied and
which are possible in supported use.
Uphold a finding when the sources or observed results establish the claimed
defect, gap in a check or unmet requirement. When the claim is unsupported,
identify the source or result that contradicts it or the missing input that
prevents a decision. Keep the original finding ID and actual check outcomes.
Record each decision and its reason in the common JSON result and accompanying
explanation.

Stop after assessment. Do not repair, dispatch a reviewer, reserve another round,
change acceptance criteria or infer commit authority.
