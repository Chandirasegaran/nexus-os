# Contributing to NexusOS

Thank you for helping. People use NexusOS as their daily computer, so a small change that is well tested is worth more than a large one.

## Before you start

1. Read [CLAUDE.md](CLAUDE.md): the rules and the map of the code. It is short, and it is for people as well as for AI agents.
2. Choose an [issue](https://github.com/Chandirasegaran/nexus-os/issues). `help wanted` is a good place to begin.
3. Write in the issue that you take it. For something new, open an issue first and wait for an answer, so that you do not build what cannot be taken.
4. Read the document of the part you change ([list](docs/README.md)).

You need Linux with Docker, about 20 GB of free disk, and patience for the first build. Nothing is installed on your computer. The [developer guide](.claude/skills/nexusos-dev/SKILL.md) has every command.

## The way of a change

1. Fork the repository, and make a branch `wip/<topic>` from `main`. One topic for each branch.
2. Write the change and its test. A bug fix comes with a test that failed before.
3. Check it: clippy, the unit tests, and the desktop scenario of the part. Look at the pictures.
4. Run the full check: push a branch `ci/<topic>` to your fork, with Actions switched on there.
5. Open a pull request against `main` and fill in the form.
6. The owner reviews and merges. A change to sign-in, disks, root services or the network takes longer, because somebody has to read it closely.

```bash
tools/dev/run.sh cargo clippy --release -p nexus-files --all-targets -- -D warnings
tools/dev/run.sh cargo test --release -p nexus-files
```

## What is not taken

- A web view, Electron, HTML or JavaScript for an interface
- Anything that closes a person's program or removes a person's file by itself
- A switch for something that does not work yet
- Code copied from a project whose license does not allow it. What is allowed is named in [THIRD_PARTY.md](THIRD_PARTY.md)
- Keys, passwords, private addresses, or names of people's computers
- Whole files reformatted, or many packages updated at once
- "Tested" without saying what was tested, and where

## Status of an issue

| Label | Meaning |
|---|---|
| none | Open, nobody works on it |
| `status: in progress` | Somebody writes it |
| `status: review` | The code is being read |
| `status: testing` | The checks run |
| `status: merge pending` | The pull request waits for the owner |
| `status: done` | In `main` |

Priorities are `urgent`, `high`, `normal` and `later`.

## Commit messages and text

- Say what a person notices: `fix(files): keep the scroll position after a rename`. Types: `feat`, `fix`, `docs`, `test`, `chore`
- Text in the interface: plain, short, in sentence case, and it says what happens
- Documents: short sentences. English is not the first language of many readers

## With an AI agent

Welcome, by the same rules. You answer for what you send: read it, run it, and be able to explain it. Point the agent to `CLAUDE.md` and the skill `nexusos-dev`, and do not pass on claims that you have not checked.

## A security problem

Please do not open a public issue. Use "Report a vulnerability" on the Security page of the repository if it is there; otherwise write to the owner through his GitHub profile, without details, and ask for a private way.

## License

NexusOS is under the [MIT license](LICENSE), and so is what you contribute.
