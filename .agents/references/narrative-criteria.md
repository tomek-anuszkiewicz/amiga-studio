# Documentation prose and narrative criteria

## All selected documentation

Apply the [shared communication rules](../../AGENTS.md#communication), providing
the context and explanations needed by the document's intended reader.

Apply these criteria within the assigned writing or review scope. A reference to
them does not authorize rewriting unrelated text or expanding a link, metadata,
language, specification or architecture assessment into a general editorial audit.
Diary preparation and compaction retain their own criteria.

State the document's purpose and main conclusion early. Use concrete terms,
active sentences and enough context for the intended reader to follow the
reasoning. Explain how something works, what limits it and what follows from
those limits. Make clear which details come from observations or approved
requirements, which you infer and which questions remain open. Choose headings,
lists, tables and diagrams that help the reader understand the material. A
fixed template is unnecessary. Remove repetition and filler. Keep the reasoning
behind the conclusions, what people saw or measured and where it came from,
caveats and useful links.

Match the structure to the type of document. In a specification, state the
contracts and constraints and show which sources or observations support them.
In a plan, state the scope, decisions and acceptance criteria. In a procedure, describe the
inputs, actions and observable outcomes. Keep operational detail
with its owner under [document/instruction ownership](information-hierarchy.md).
For selected reorganizations, read the complete target and the relevant source
material. Compare the versions to check that the knowledge remains and the
links resolve.

## Read the text as its intended reader

Read the assigned text in the order the reader would use it. Use the document,
its links and what that reader already knows about the task. At each action
or decision, check who acts, which object or record they use, what permits the
action, what they do and how they recognize the result. State the condition
where the reader needs it. Check what the reader should do if a required input
is missing or a check fails.

Check ordinary words with a project-specific meaning, unexplained letters,
pronouns or labels, and broad names that cover several different actions. Name
the specific object or action the reader needs. Use plain words where you can.
Keep actual labels, commands and code names when readers need them, and explain
what they mean or do wherever the reader could misread them.

Check claims against the sources. Say what a rule or setting specifies, which
action someone took and what they observed. Preserve the conditions, exceptions,
failed or partial results and the exact scope of earlier checks. If a decision
remains open, name the condition, approval, record, comparison or observation
still needed and say what depends on it. If an earlier test used a different
save file, say which file it tested and what remains unverified for the file
now under review.

## Public guides

Identify who reads the guide and what they want to do. Start at the screen
they see, name the available control and show the result they should see
after using it. Use the actual labels and state which platforms offer each
action. Keep implementation details with their technical owner. Walk through
the instructions in the application and check the GitHub and offline
presentation when both use the same source.

## Narrative articles

Use this section when writing or reviewing a methodology article, essay,
retrospective or case study. Lead with the central conclusion or
architectural choice, normally in the opening 20–50 lines. Choose section boundaries that fit the article.

| Progression | Contribution |
| --- | --- |
| Core conclusion | The decisive result, architectural choice or useful mental model |
| Strategic and human constraints | The problem, stakes, bottlenecks and failed approaches that made the decision necessary |
| Architectural solution | Mechanisms addressing those constraints, with a diagram when useful |
| Execution realities | Hardware timing, host execution, memory or compiler constraints established by sources or observations |
| Tactical workflow | Relevant procedures, limits of the observations and operational requirements, linking their owners |
| Synthesis and references | Connections and useful sources without repeating the article |

Place new findings where they advance the argument. Put a revised main
conclusion near the opening. Explain any essential method
alongside the solution, and put commands with the procedure that uses them.
Check the final sections and appendices for conclusions that belong earlier.

When restructuring, keep explanations of how the system works, what people saw
or measured and where it came from, caveats, formulas, timing tables, diagrams
and useful links. Remove duplication and, when authorized, move detail to the
reference that owns it and link to it. Preserve
unique reasoning even when working toward a size target. Apply [Documentation Value](documentation-criteria.md#documentation-value)
to choose retained knowledge, and distinguish what sources and observations
establish from what you infer.
Compare the final diff for completeness and resolving links. Ordinary article work
does not authorize staging, commits or unrelated audits.
