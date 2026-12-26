# Install guild tools together

New to Guild? [Guild by example](GUILD.md) follows one piece of work through the tools and says what each one is for.

Choose the capabilities you want. Task tracking and relay's local registry work independently. You can also use hq to inspect harness capabilities and lore to read and check the instruction corpus without installing either into a harness home.

**Give this instruction to an agent** and replace the selection as needed.

> Use this INSTALL.md to install tasks and relay for my user on Linux. Run the checks for both. Use a persistent source directory and a user-owned binary directory. Show me the executable paths, revisions and check results. Leave my existing harness configuration alone.

You can request any subset of **tasks, relay, hq, lore, ops, flows, obs and band**, or say **all**. For an all request, work through the sections below in order, skipping unselected and inaccessible components. Report the access or prerequisite that blocked each selected component. Count a component as ready only for the capability its check exercised.

## Before installing

Use Linux for these instructions. Check the prerequisites of each selected row. Use the user's stable source directory (`srcdir` below) and a dedicated install prefix (`prefix`). Both variables must be absolute. For example, in a POSIX shell:

```sh
srcdir="$HOME/.local/src/guild"
prefix="$HOME/.local/share/guild"
mkdir -p "$srcdir" "$prefix/bin"
export PATH="$prefix/bin:$PATH"
```

The public steps below use Git over HTTPS and need no GitHub account. They assume empty destinations. On a repeat run, check the existing checkout's origin, revision and local edits, and the target of an existing executable. Reuse a matching installation. Leave conflicting files in place and report them. Use a fresh prefix if an existing installation should remain in use. The PATH change above lasts for this shell.

| Selection | What you get | Additional prerequisites |
| --- | --- | --- |
| tasks | Tracker executable | Git, current stable Rust/Cargo with a system linker, Python 3.11+, just |
| relay | CLI for the local agent registry | Git, Node.js 22+ and npm |
| hq | Capability facts from the checkout | Git, Python 3.11+, just. Add tasks for session discovery |
| lore | Instruction corpus and its consistency check | Git, Python 3.11+ |
| ops, flows, obs, band | Capability-specific paths below | Source access and the prerequisites listed for each |

## Install the selected public components

Run each selected block with exit-on-error enabled (`set -e` in sh). If a step fails, stop that component and report which step failed. Continue with independent selections. The install directories persist because some executables run from source.

### tasks

```sh
git clone --branch main https://github.com/khughitt/tasks.git "$srcdir/tasks"
(cd "$srcdir/tasks" && just setup && CARGO_INSTALL_ROOT="$prefix" just install)
"$prefix/bin/tasks" --version
```

The version should identify the commit you built. From a Git checkout with an initial commit, `tasks init --prefix demo` followed by `tasks list` exercises a new tracker. Choose an unused prefix and a project meant for initialization. To track a project, initialize the user's chosen repository or register its existing records. The project README covers project-local and user-wide skills. The latter writes links into two agent homes and is optional. [First project and skills](README.md#quick-start) · [Existing records](docs/project-operations.md#layout-and-adoption)

### relay

For the standalone CLI, install the tagged source and its locked runtime dependency. For a runtime managed by hq, follow the pin in **that hq checkout's** `relay/package.json` and its relay runbook instead.

```sh
git clone --branch v0.8.0 --depth 1 https://github.com/khughitt/relay.git "$srcdir/relay"
(cd "$srcdir/relay" && npm ci --omit=dev --ignore-scripts --no-audit --no-fund)
ln -s "$srcdir/relay/bin/relay.js" "$prefix/bin/relay"
"$prefix/bin/relay" list --json
```

Expect a JSON registry snapshot. A new registry can be empty. This gives other programs a `relay` command on PATH. Wiring hooks into a harness and running the inbox service are separate operations. [Relay usage](https://github.com/khughitt/relay#usage) · [hq runtime pin](https://github.com/khughitt/hq/blob/main/docs/runbooks/relay-runtime.md)

### hq

```sh
git clone --branch main https://github.com/khughitt/hq.git "$srcdir/hq"
(cd "$srcdir/hq" && just setup && tools/harness-facts check)
```

Setup configures Git hooks and seeds the operator's `local/` repository from `examples/harnesses/`. The facts check validates the supplied capability inventory. With tasks on PATH, run `"$srcdir/hq/tools/hq" sessions -n 1` to list sessions. hq uses tasks to resolve session working directories; an empty home can return a successful empty listing without exercising this dependency. Full home linking needs the owners and files named in `links.toml`, including projects outside this guide, and operator-specific configuration. Review that manifest and use its preview before choosing to adopt any links. [Home links](https://github.com/khughitt/hq/blob/main/docs/home-links.md)

### lore

```sh
git clone --branch main https://github.com/khughitt/lore.git "$srcdir/lore"
"$srcdir/lore/bin/lore" context check
```

This checks the shipped corpus. Use `instructions/AGENTS.md` and `skills/` from the checkout. To develop the corpus, the repository's `just setup` also fetches two pinned submodules and installs a locked test environment with uv. Delivering profiles into a live harness needs the tasks registry, the operator's own profile values and hq. Review the supplied account and policy examples before adoption. [Context commands](https://github.com/khughitt/lore/blob/main/docs/context-selection.md#commands) · [Profile delivery](https://github.com/khughitt/lore/blob/main/docs/profile-delivery.md)

## Components requiring source access

Use these steps when the user supplies the corresponding checkout or has access to its repository. The GitHub names are `khughitt/ops`, `khughitt/flows`, `khughitt/obs` and `khughitt/band`. Clone `--branch main` over HTTPS into `"$srcdir/<name>"`, or use the specific revision supplied. For obs, include tasks and a full hq checkout even when selected on its own. If access is missing, finish the other selections and identify the blocked component. Run each command from its named checkout.

| Component | Install and check | Additional integration |
| --- | --- | --- |
| ops | With Python 3.11+, Git and just, run `just setup` then `python3 bin/tt demo -- true`. A successful run records a timing row. | Individual tools run from `bin/`. The optional `just install` links timing commands into the user's bin directory. Vendoring and maintainer checks use a configured tasks registry. |
| flows | With Python 3.11+ and Git, create a checkout-local environment (`python3 -m venv .venv`), activate it (`. .venv/bin/activate`), and run `python -m pip install jsonschema==4.26.0` and `bin/flow-graph check`. Also run `bin/flow-state check "gate: scoped — adopted"`. | Keep the environment active when running the graph and gate tools. Task queries use tasks and its registry. Typed human gates add relay. The shipped `skills/flow/` describes using those tools on registered work. |
| obs | Install tasks first. Use Linux with procfs, Python 3.11+, Git and just. Keep a full hq clone with the decoder revisions required by the obs checkout. Run `OBS_HQ_GIT="$srcdir/hq" just setup`, then `bin/obs --help`. If setup names a missing revision, report it with the two checkout revisions. | For a functional check, use the fixture below. Scanning the user's own transcripts and enabling periodic collection are separate choices. |
| band | Use the intended `main` checkout. With Linux, Git, Node.js 26+ and npm, run `npm ci --omit=dev --ignore-scripts --no-audit --no-fund`. Run `bin/band sweep` for a read-only readiness check. Report a missing policy or registry as a configuration prerequisite. | Supervised task work needs a registered target, compatible tasks writer, a resolvable lore profile, hq's pinned Pi and capability facts, the appropriate flows reviewer helper, flock, a systemd user manager and operator policy. The checkout's README describes credentials, local models and the admission setup. Provisioning dependencies or listing candidates does not authorize a model run. |

For an obs fixture check, start in the obs checkout after setup. Use an empty temporary home/config/state and keep the installed tasks executable on PATH. The fixture is bundled with obs.

```sh
(
  set -eu
  smoke=$(mktemp -d)
  trap 'rm -rf -- "$smoke"' EXIT
  mkdir -p "$smoke/home"
  fixture_obs() {
    env -i PATH="$PATH" HOME="$smoke/home" XDG_DATA_HOME="$smoke/data" \
      XDG_CONFIG_HOME="$smoke/config" XDG_STATE_HOME="$smoke/state" \
      OBS_CODEX_SESSIONS="$PWD/tests/fixtures/session-logs/home/.codex/sessions" \
      bin/obs --state-dir "$smoke/index" "$@"
  }
  fixture_obs index --harness codex --json > "$smoke/index.json"
  fixture_obs index-state --json > "$smoke/state.json"
  python3 - "$smoke" <<'CHECK'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
indexed = json.loads((root / "index.json").read_text())["files"]["codex"]["indexed"]
files = json.loads((root / "state.json").read_text())["files"]
ready = sum(row["harness"] == "codex" and row["ready"] is True for row in files)
if (indexed, len(files), ready) != (3, 3, 3):
    sys.exit(f"Expected three ready Codex fixtures. Indexed {indexed}, found {len(files)}, ready {ready}.")
print("Indexed three Codex fixtures, all ready.")
CHECK
  fixture_obs report context --json
)
```

For each selected project, report the checkout commit (`git rev-parse HEAD`), command location, successful checks and any remaining prerequisites. Keep the source and prefix directories for future use.
