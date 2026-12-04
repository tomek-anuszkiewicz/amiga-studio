# Specification compliance guidance

The shared [specification authority](../../AGENTS.md#specification-authority)
defines which requirements take precedence and how to resolve conflicts. Apply
this guidance to selected code changes, documentation updates and reviews. If
the requested work is an assessment only, report conflicts and leave the
requirements, code and reference data as they are.

## Unspecified Technical Details

Choose an unspecified technical detail when it stays within the approved
requirements and scope. If deciding it would change a requirement or introduce
behavior beyond that scope, identify the behavior decision the user must make.

## Specification Changes Before Implementation

Record the approved change in the owning specification before implementing it.
Use that requirement to resolve differences in the authorized implementation and
tests, even if the current code differs. If another change is needed outside the
authorized scope, name the affected requirement and the remaining work. Keep
reconciliation open until the approved requirement and implementation agree.

For provisional `delay_cck` and `MutationMode` choices, use the
[register mutation modeling guidance](register-mutation-modeling.md#provisional-register-mutation-parameters).
Reference traces, baselines, vectors and comparison masks follow
[reference artifact integrity](protected-verification.md#reference-artifact-integrity).
