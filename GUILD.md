# Guild by example

Guild is a set of tools for people who work with coding agents. They record the work, check
it, bring decisions to a person and show afterwards what happened. You can use one tool or
several. This page follows one piece of work through them, then lists all twelve.

To install, go to the [install guide](https://github.com/khughitt/tasks/blob/main/INSTALL.md).

## One review, start to finish

An agent has written a short design for exporting data. Nobody should build it until the
design has been reviewed and a person has agreed to it.

1. **The work has a record.** [Tasks](https://github.com/khughitt/tasks) holds it as a
   Markdown file with an ID, such as `demo-1a2b3c`. The design is an ordinary file in Git,
   and the task links to it. The author commits each version before asking for a review, so
   earlier drafts can be recovered.
2. **A second agent reviews the design.** It asks for one change. The author makes it, and
   the reviewer accepts the new version.
   [Flows](https://github.com/khughitt/flows) stores each review with the task and records
   which version of the file was read.
3. **A person is asked.** Flows posts a question naming that same version, and
   [Relay](https://github.com/khughitt/relay) holds it until someone answers at the terminal
   or, with Transponder, on a phone. The choices are to accept or to request changes.
4. **The person requests changes.** They want a header row in the export. The reviewer had
   accepted this version, but that doesn't settle it. Flows records the request and the design
   stays unapproved.
5. **The work goes back.** The author adds the header row and commits it, the reviewer reads the
   third version, and the person is asked again. This time they accept, and Flows marks the
   design as approved.

The task now holds the whole story:

| Round | Who | Answer | Version of the design |
| --- | --- | --- | --- |
| 1 | Reviewer | Revise | First |
| 2 | Reviewer | Accept | Second |
| 3 | Person | Request changes | Second |
| 4 | Reviewer | Accept | Third |
| 5 | Person | Accept | Third |

### Who decides

The reviewer gives a judgment and the person makes the decision. Relay carries the question
and the answer without deciding anything. An approval covers one version of the
file, so an edited copy is not the approved one. It also covers only the design. Merging or
publishing the finished work is a separate decision for a person to make.

### Finding the version later

Each round, whether a reviewer or a person answered, has a small file attached to the task.
For round 3, run:

```sh
tasks doc <task-id> files:round-spec-3.json
```

Change the 3 for another round. In the output, `blob` under `artifact` is a fingerprint that
Git computes from the design's exact contents. Here it is the same for rounds 2 and 3, because
the person sent back the version the reviewer had accepted. It is different in round 4, and
round 5 matches round 4.

With that ID, in the repository that holds the design:

- `git cat-file -p <blob-id>` prints that version. This works because each version was
  committed. The ID alone can't bring back a draft that was overwritten first.
- `git hash-object <file>` prints the ID of the copy you have, so you can compare the two.

The round file says which version was read, not what the answer was. For proof of approval, run
`tasks show <task-id>` and find the note that starts with `gate: designed`. The ID after
`revision:` is the approved version.

[Obs](https://github.com/khughitt/obs) reads the same records afterwards, across projects. It
counts all five rounds and their answers. It can also give the version for the reviewer's
rounds, currently
[from Python](https://github.com/khughitt/obs/blob/main/docs/outcomes.md#which-revision-did-a-recorded-review-cover)
rather than a command. It reports the version as unknown for the person's rounds, so use the
task for those.

### Trying it

There are two separate walkthroughs, each with its own task.

1. **Record one gate.** A *gate* is a point the work can't pass without the right evidence,
   such as the person's approval above. This
   [short example](https://github.com/khughitt/flows/blob/main/docs/runbooks/tracked-gate.md)
   needs only Tasks and Flows. It creates a throwaway task and removes it at the end.
2. **Ask a person.** The
   [approval guide](https://github.com/khughitt/flows/blob/main/docs/runbooks/typed-gate-live.md)
   also needs Relay, with `relay serve` running to hold the question. Use a different task here:
   an open one, set to the planned process, that links to your design.

To read the results in Obs as well, you need Obs and a full checkout of HQ. Neither walkthrough
needs the other tools.

## The twelve tools

A *harness* is the program an agent runs in, such as Claude Code or Codex. "Install guide"
means the tool has a section in the guide linked above.

| Tool | What it does | Who or what uses it | How to get it |
| --- | --- | --- | --- |
| [Tasks](https://github.com/khughitt/tasks) | Keeps the work, its decisions and its evidence | People, agents and most of the tools below | Install guide |
| [Flows](https://github.com/khughitt/flows) | Defines the steps work goes through and checks the evidence for each one | Agents following a workflow, and Obs reading the results | Install guide |
| [Relay](https://github.com/khughitt/relay) | Carries questions and answers. Also tells other tools what each agent session is doing, and lets a check you install stop an action before it happens | Harnesses, Flows, Familiar and Transponder | Install guide |
| [Obs](https://github.com/khughitt/obs) | Reconstructs what agents did, what it cost and what they left unfinished | The person running the agents | Install guide |
| [Lore](https://github.com/khughitt/lore) | Assembles what an agent is told: general instructions, how-to guides called skills, and a profile for each kind of project | Agent sessions, and some of the workers Band starts | Install guide |
| [HQ](https://github.com/khughitt/hq) | Connects each harness to its settings, instructions and skills, and to the tools that listen to it | Harnesses on your machine | Install guide |
| [Band](https://github.com/khughitt/band) | Runs agents on tasks, within limits you set. Today that means very small coding tasks and a few other narrow jobs, with a person starting each run and deciding whether to merge. Teams of agents are a goal | A person handing over a task from Tasks | Install guide |
| Ops | Keeps the checks and conventions that the other repositories share | People maintaining those repositories, which carry their own copies | Not public yet. You can install the other tools without it |
| [Tasks-tui](https://github.com/khughitt/tasks-tui) | Shows Tasks in the terminal, including the decisions waiting for you | People who use Tasks | [Its README](https://github.com/khughitt/tasks-tui#install) |
| Transponder | Shows Relay's questions in a phone browser | A person away from their desk | Not public yet. You can answer at the terminal instead |
| [Familiar](https://github.com/khughitt/familiar) | Gives each agent session a pet that reacts to what it is doing | People watching their sessions | [Its README](https://github.com/khughitt/familiar#install) |
| [Forge](https://github.com/khughitt/forge) | Draws new pet themes from pictures you pick. Drawing uses a paid image service | People who want their own Familiar theme | [Its README](https://github.com/khughitt/forge#install) |

Tasks-tui, Transponder, Familiar and Forge are companions. Everything in the review example
works without them.

## A neighbor: Autonomy

[Autonomy](https://github.com/verifiably/autonomy) limits what an agent can reach during a run
and checks what it did before the result is used. It belongs to
[Verifiably](https://github.com/verifiably/docs/blob/main/overview.md), a separate family of
tools for reproducible science. Band can start some of its work inside it, such as
[science conversations with set limits](https://github.com/khughitt/band/blob/main/docs/conversations.md).
Ordinary agent sessions don't run inside it, and you don't need it to install or use Guild.
