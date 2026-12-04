# Editor Support for Exact Contract and Forma

- **VS Code / Cursor / Windsurf / VSCodium**: see [vscode/README.md](vscode/README.md).
  Provides TextMate grammars for `.contract` and `.forma`, snippets, `$exact-contract`
  problem matcher, and opt-in hooks for TypeScript 7 content mappers
  ([content-mapper](content-mapper)) and `contract fmt` / warnings.
- **Neovim**: copy or source [neovim/exact-contract.lua](neovim/exact-contract.lua)
  for `.contract` and `.forma` filetypes, comment strings, and 2-space indentation.
- **Helix**: merge [helix/languages.toml](helix/languages.toml) into
  `~/.config/helix/languages.toml`.
- **Tree-sitter (Neovim, Helix)**:
  [tree-sitter-contract](https://github.com/joshuadavidthomas/tree-sitter-contract) is a
  community-maintained grammar for `.contract`, with highlight, indent and fold queries;
  its README has the setup. Expo does not maintain it or check it against the compiler.
  At its commit `4eea641` it parsed every `.contract` file here that the compiler
  accepts. `.forma` has no tree-sitter grammar. In Helix, add `grammar = "contract"` to
  the `exact-contract` entry above; do not add a second entry.
- **Sublime Text / Shiki / Bat / GitHub Linguist**: reuse
  [vscode/syntaxes/exact-contract.tmLanguage.json](vscode/syntaxes/exact-contract.tmLanguage.json)
  and [vscode/syntaxes/exact-forma.tmLanguage.json](vscode/syntaxes/exact-forma.tmLanguage.json)
  directly.
