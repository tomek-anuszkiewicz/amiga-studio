---
name: TA-WF-Step-report-word-usage
description: Rank uncommon words in project-authored Markdown, assess vague wording in context, and suggest vocabulary exclusions. Use for a requested word-usage report or when closing a milestone.
---

# Report words that may hide an unclear explanation

The main session prepares this editorial report to help the user find recurring
vague wording. Counts cover the full scan. Base editorial judgments on the
source examples and surrounding text you inspect. Spelling and the checks
required to close a milestone have their own procedures. Follow the
[result contract](../../references/workflow-contract.md) and
[communication rules](../../../AGENTS.md#communication).

From the selected checkout, run the report with a Python environment that has
the Markdown parser, `markdown-it-py`, and its dependencies.

```text
python .agents/skills/TA-WF-Step-report-word-usage/scripts/rank_words.py --output .agent/tmp/word-usage/report.json
```

If a required package is missing, install the requirements only with the user's
authorization under the [development setup rules](../../references/developer-setup.md).
Run the setup command in the Python environment that will run the report and
its tests.

```text
python -m pip install -r .agents/skills/TA-WF-Step-report-word-usage/requirements.txt
```

If a required package remains unavailable, name it and report that the
word-usage report could not run. For a milestone, also report the actual
verification, roadmap and diary outcomes.

The script reads the current contents of tracked Markdown and new Markdown
files that Git does not ignore. Its fixed scope covers root project
documents, agent instructions, Design notes, reader documentation and the
selected tool, test and benchmark documentation. It excludes reference books,
`ref_src/`, `tools/bootstrap/books/`, task archives, dependencies and generated
outputs. Use the paths and directory totals in the report to describe the
scan within that fixed scope.

In the rest of the checkout, the script lists Markdown file names and skips
known ignored source collections and build and cache directories. For each
unclassified directory, it reports example paths and leaves their contents
outside the scan and the word counts. Include these notices so the user can
decide whether each directory belongs in a future scan or in the ignore rules.

The report runs offline and uses bundled lists of excluded words. It treats
upper- and lowercase as equivalent and counts different word forms separately.
It includes backtick-fenced bodies, including in quotes and lists, and skips
their fence markers and language labels. It counts visible link labels and
excludes link destinations, titles, frontmatter, comments in ordinary Markdown,
tilde-fenced blocks and paths. In ordinary Markdown, emphasis, strong emphasis,
and paired double tildes for strikethrough can appear within a word.
Samples show the original line where the visible word begins.
See the bundled lists of [common words](assets/common-words.txt) and
[project vocabulary](assets/project-words.txt) and the guidance on
[where they come from and how to maintain them](references/vocabulary.md).

For each of the top 20 words, review the examples in the report. It shows up to
three examples per word, each from the first counted occurrence in a different
document. Read the surrounding text when an example leaves the meaning
unclear. Use that context to decide whether the word names something
useful, is a candidate for exclusion or obscures who acts, what happens or which
condition applies. Explain differences between uses. If the examples leave the
assessment uncertain, state the limit of the sample or inspect more occurrences
and cite their locations. Frequency and absence from the common-word list
alone establish neither misuse nor an English proficiency level.

Show the 20 highest-ranked words and give each word's occurrence and document
counts. If fewer than 20 words remain, show them all and state how many there
are. Keep the ranking from the stored filters. Separately suggest ordinary
English words or established project terms to exclude in a future run. Explain
each suggestion from its use in context. For familiar abstract words,
frequency alone gives insufficient reason to suggest an exclusion.

Give a short assessment of the most significant wording concerns, with
examples and their locations. Where useful, show how naming the actor, action,
data or result would clarify the wording. Preserve the original requirements
and the limits of what the sources or observations establish. End the prose
report with a short account of the scanned directories and excluded source
collections, followed by any newly discovered directories that need a scope
decision.

Report any files the script could not read or other missing inputs. An
incomplete scan cannot establish that the ranking is complete. Present word
frequencies and editorial findings without a pass/fail threshold. The assignment
ends with the report and suggested exclusions. Changes to source documents,
code names or filters and any follow-up operation require a separate decision
from the caller.
