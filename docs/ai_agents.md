# Working with an AI agent

Ask the agent in plain language or name a repository skill. You can request a
single operation or specify a sequence, such as planning, implementation, review
and merge. The main session selects a skill based on your request and the active
task. It coordinates the steps you authorized and follows the
[shared instructions](../AGENTS.md) on scope, authorization, preservation and
reporting.

## Find the right guide

| Question | Start here |
| --- | --- |
| Who plans, implements, reviews or runs checks? How are models selected? | [Agent roles](../.codex/agents/README.md) |
| How do I start, verify or close a task? Which skills handle those operations? | [Task workflow and skills](../.agents/skills/README.md) |
| How do reviews and corrective passes work on master? | [Review and correction flow](../.agents/skills/README.md#verify-master) |
| What should an operation report? | [Skill result contract](../.agents/references/workflow-contract.md) |
| How do I run tests, quality checks or coverage? | [Verification commands](../tools/verify/README.md) |
| How do I investigate CPU verification failures? | [CPU diagnostic guidance](../.agents/references/cpu-diagnostics.md) |
| How do graph navigation, RAG, hardware sources and screenshots help? | [Knowledge tools guide](../.agents/references/knowledge-tools.md) |
| Where are telemetry and execution archives documented? | [Capture guide](../tools/telemetry/README.md) |

Authorize stages one at a time or as a sequence. After a stage ends, the main
session can start the next one if you authorized it, the required steps passed
and their results are available.

The [result contract](../.agents/references/workflow-contract.md#inputs-and-outputs)
asks the main session to explain what changed, which checks ran, what they found
and what remains. The agent points to the changes and results that support the
summary and can link a saved result when useful. The
[result schema](../.agents/references/result.schema.json)
defines the format agents use to hand back or save results.
