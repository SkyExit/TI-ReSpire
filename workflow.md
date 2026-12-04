# Repository workflow

## Documentation and MCP

- Write and maintain repository documentation in English, including the README, developer guides, and public patch notes. Keep exact UI labels, commands, and quoted source text where readers need them.
- Write the MCP server instructions, tool descriptions, input descriptions, and client guidance in English. Update them alongside behavior and schema changes.

## Patch notes and releases

- Update the public [Patchnotes.md](Patchnotes.md) in the same change whenever behavior, compatibility, installation, or documentation changes for users. Describe what changed and include any required upgrade steps. Keep internal diagnostics and private details out of the public notes.
- Add changes under the upcoming version at the top. Use a heading such as `## v0.4.3-BETA (Unreleased)`. Keep previous versions in newest-first order.
- Match the section's version to the Cargo workspace version. Remove `(Unreleased)` when preparing the release for publication. The release workflow takes the GitHub draft's description from that version's section.
