# Contributing to the Neurotrader plugin skeleton

This page says how you can take part in the development of the skeleton. At present that means
issues. We read every issue, and we do not yet merge pull requests from outside Sigmastone. The
page also records the rules that every change to this repository follows and the checks that a
change must pass. The last section says what belongs in the skeleton and what does not.

The page is about the skeleton itself. It says nothing about the plugin that you build from a copy
of the skeleton. That plugin is your own work, and none of these rules apply to it.

## Issues

An issue is the way to propose a change. Open one at
<https://github.com/sigmastone-io/neurotrader-plugin-skeleton/issues> when the skeleton does not
build, when the example algorithm does something that its comments do not say, or when the README
leaves a question open.

For a defect, we need enough to see the problem ourselves. Name the commit of the skeleton, the
output of `rustc --version` and your operating system, and say what you expected and what happened
instead. If the plugin builds but Neurotrader refuses it, add the version of Neurotrader and the
message that it shows.

Many problems that show in the skeleton belong to the SDK that it is built on. If you are not sure
which of the two is at fault, open the issue here, and we move it.

Do not report a security problem in an issue, because an issue is public before a fix exists.
[SECURITY.md](SECURITY.md) describes how to report one in private. A question about the
application itself goes to support@sigmastone.io.

## Pull requests

We do not merge pull requests from outside Sigmastone at present, because the terms on which we
take code from other authors are not decided yet. The workflows of this repository also start only
on a push to it, so a pull request from a fork gets no checks. If you have found the cause of a
defect, or you know how a change should look, describe it in an issue. We then make the change
ourselves and name the issue in the commit. This section will change when the terms are decided.

## Rules of a change

The rules of this section hold for every change that we make. They will hold for contributions
from outside once pull requests are open.

A change is made on a branch that starts from `dev`, and it reaches `dev` through a pull request.
`dev` is the default branch and the only one that lasts.

The first line of a commit message says what the commit does, as a sentence without a full stop,
for example "Name the SDK commit the engine is built with". A message is written in ASCII. It
therefore uses the hyphen and straight quotes, and no typographic dashes. Each commit has one
author and is signed off with `git commit -s`, which adds a `Signed-off-by` line with the name and
the address of the author. A commit carries no `Co-Authored-By` line.

Every source file starts with two SPDX lines, which name Sigmastone OÜ as the holder of the
copyright and MIT-0 as the licence. A new file gets the same two lines.

## Checks

A change must pass the following commands. Run them in the folder of the repository.

```bash
cargo +nightly fmt --check
cargo clippy --all-targets -- -D warnings
cargo build --release
cargo test
```

The format check needs the nightly toolchain, which `rustup toolchain install nightly` installs.
The file `rustfmt.toml` uses options that the stable rustfmt does not have, and the stable
`cargo fmt` reports success without applying them. `cargo +nightly fmt` without `--check` rewrites
the files.

The build must leave `Cargo.lock` as it is. The lock file is committed, because it records the
versions that the example was built and tested with. A change to a dependency changes the lock
file in the same commit.

The workflow `.github/workflows/rust.yml` runs these checks for every push to this repository on
Linux.

## Code style

The sources are formatted by rustfmt with the settings of `rustfmt.toml`, and code and comments are
up to 150 columns wide. The comments of the example are part of what the skeleton is for. They tell
a reader who has never written a plugin why each part is there, in complete sentences. A change to
the example keeps its comments true.

## Scope

The skeleton is the smallest complete plugin. It holds one example algorithm that uses every hook
of the SDK once, and the tests of that example. A second example, a helper library or a further
dependency makes the starting point larger for every author, and a proposal to add one will usually
be declined.

Neurotrader starts a new project from the branch `dev` of this repository, as that branch stands
at the moment the user asks for the project. A change that is merged here therefore reaches every
installed Neurotrader at once. For that reason the SDK is named by commit in `Cargo.toml`. The
commit is the one that the released Neurotrader is built with, and it moves only together with a
release. A proposal to move it, or to use a function of the SDK that a released Neurotrader does
not have yet, has to wait for that release.

A new project keeps every file of this repository except `README.md` and the folder `.github`.
Files that describe the repository and not a plugin, such as this page, therefore belong in
`.github`.
