# Reference Book Metadata

Place the frontmatter on the first line of every Markdown file in a book directory
under `Obsidian/Amiga/Reference/`. Include `title`, `book`, `chapter` and `tags`.
Set `book` to the source title or the identifier for a composite publication.
Set `chapter` to the section or unit, including the contents or front matter.
If the file uses `manual`, rename that field to `book` and keep its value.

Include `reference`, `book` and `chapter` in the tags. Keep relevant existing
tags and add topics supported by the content. Reuse lowercase, hyphenated
tags and include `amiga` for Amiga content. The book title alone is
insufficient evidence for a topic.

The repository verifier checks the metadata in every local Markdown file in
the vault, including ignored books. It reports problems without editing source
notes. For missing metadata, list each affected path and propose the frontmatter
it needs. Obtain approval before editing the source notes. Review the topics even
when the structural check passes.
