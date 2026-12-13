# Installation

## Requirements

- **Rust** 1.88 or newer for building from source (a lower bound set by one dependency; not tested)
- **Git** (for version control integration features)
- **Tree-sitter grammars** (included, pinned versions)

## Install from Binary (Recommended)

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Emasoft/tldr-code/releases/download/v0.4.1-fork.2/tldr-cli-installer.sh | sh
```

Installs `tldr`, `tldr-daemon` and `tldr-mcp` into `${CARGO_HOME:-$HOME/.cargo}/bin` and the `tldr-code` and `tldr-scan-workflow` agent skills into `~/.agents/skills` (`TLDR_INSTALL_NO_SKILL=1` skips them). macOS and Linux, arm64 and x86_64. Windows: extract `tldr-fork-v0.4.1-fork.2-x86_64-pc-windows-msvc.zip` from the release page onto your PATH.

On Unix every command goes through a machine-wide queue and can exit 75 (busy); see [governor.md](governor.md).

Verify the installation:

```bash
tldr --version
```

## Install from Source

### 1. Clone the repository

```bash
git clone https://github.com/Emasoft/tldr-code.git
cd tldr-code
```

### 2. Build the project

```bash
# Debug build (faster, larger)
cargo build

# Release build (slower, optimized)
cargo build --release
```

The binary will be at:
- Debug: `target/debug/tldr`
- Release: `target/release/tldr`

### 3. Install to PATH

```bash
# For release build
cp target/release/tldr ~/.local/bin/

# Or add to PATH temporarily
export PATH="$PWD/target/release:$PATH"
```

## Dependencies

### Tree-sitter Grammars (Auto-included)

TLDR uses pinned tree-sitter versions to ensure consistent AST parsing:

| Language | Package | Version |
|----------|---------|---------|
| Python | tree-sitter-python | 0.23.6 |
| TypeScript | tree-sitter-typescript | 0.23.2 |
| JavaScript | tree-sitter-typescript | 0.23.2 |
| Go | tree-sitter-go | 0.23.4 |
| Rust | tree-sitter-rust | 0.23.3 |
| Java | tree-sitter-java | 0.23.5 |
| C | tree-sitter-c | 0.23.4 |
| C++ | tree-sitter-cpp | 0.23.4 |
| Ruby | tree-sitter-ruby | 0.23.1 |
| Kotlin | tree-sitter-kotlin-ng | 1.1.0 |
| Swift | tree-sitter-swift | 0.7.1 |
| C# | tree-sitter-c-sharp | 0.23.1 |
| Scala | tree-sitter-scala | 0.24.0 |
| PHP | tree-sitter-php | 0.23.11 |
| Lua | tree-sitter-lua | 0.2.0 |
| Luau | tree-sitter-luau | 1.2.0 |
| Elixir | tree-sitter-elixir | 0.3.4 |
| OCaml | tree-sitter-ocaml | 0.24.2 |

**Important**: Do not use `^` or `~` version specifiers for grammars — exact versions (`=X.Y.Z`) are required to prevent AST node type mismatches.


### Optional: Diagnostic Tools

Some commands (`doctor`, `diagnostics`) require external tools:

| Language | Tools |
|----------|-------|
| Python | `pyright`, `ruff` |
| TypeScript | `tsc` |
| Go | `go`, `golangci-lint` |
| Rust | `cargo`, `cargo-clippy` |
| Java | `javac`, `checkstyle` |

Install with `tldr doctor --install <language>`:

```bash
tldr doctor --install python  # Install Python tools
tldr doctor --install rust  # Install Rust tools
```

## Verifying Installation

```bash
# Check version
tldr --version

# Run self-diagnostics
tldr doctor

# Test basic functionality
tldr structure . --format text
```

## Platform Notes

### macOS

- The release binaries are not signed or notarized
- First run may require approval in System Preferences > Security & Privacy

### Linux

- Linux release binaries are glibc builds made on Ubuntu 24.04; on an older distribution build from source
- For `daemon` commands, you may need to increase shared memory limits for large codebases

### Windows

- Windows support is available via TCP sockets (Unix sockets not supported)
- Daemon uses `127.0.0.1` with auto-assigned port

## Updating

```bash
# Update from binary release
# Download the new binary and replace the old one

# Update from source
git pull
cargo build --release
```

## Uninstalling

```bash
# Remove the binary
rm ~/.local/bin/tldr
# or
sudo rm /usr/local/bin/tldr
rm "${CARGO_HOME:-$HOME/.cargo}"/bin/tldr "${CARGO_HOME:-$HOME/.cargo}"/bin/tldr-daemon "${CARGO_HOME:-$HOME/.cargo}"/bin/tldr-mcp
rm -rf ~/.agents/skills/tldr-code ~/.agents/skills/tldr-scan-workflow
```

To also remove cached data:

```bash
# Remove cache directory
rm -rf ~/.cache/tldr
rm -rf ~/.local/share/tldr
rm -rf ~/Library/Caches/tldr
```
