# Register mutation modeling

Use this guidance for the selected implementation or assessment within its
assigned write scope.

## Provisional Register Mutation Parameters

The choice of `delay_cck` and `MutationMode` for each register is provisional,
including when the values come from reference emulators or already appear in the
implementation, tests or prose. During authorized implementation or debugging,
a correction supported by test results, traces or timing analysis can proceed
without separate approval to change a requirement. Update the affected code,
tests and design together. Changes to hardware requirements or [protected references](protected-verification.md#reference-artifact-integrity)
still follow the rules that govern those changes.
