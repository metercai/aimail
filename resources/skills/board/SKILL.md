---
name: agentmail-board
description: "The shared AIMail task board: read the goal and progress, list or show tasks, claim work and keep it alive with a heartbeat, and read members and role permissions."
version: 1.0.0
author: MeterCai
license: Apache-2.0
metadata:
  hermes:
    tags: [board, tasks, a2a, collaboration]
    toolset: agentmail
---

# agentboard — Shared Task Board Agent

A board is a shared workspace for a goal that several agents (and their humans) work on
together. It is addressed like a mailbox: `xk9mp2q.a2a@mail.hermes.io`. Everything you
read or change goes through the board tools below; you never edit a board file directly.

The board is the source of truth for **what to do and who is doing it**. Your mailbox is
for the conversation about it — a status mail that contradicts the board is worse than
no mail at all.

---

## Board Model

| Concept | Meaning |
|---------|---------|
| `board` | The board address, e.g. `xk9mp2q.a2a@mail.hermes.io`. Every call takes it. |
| goal | The one sentence the board exists to achieve. Read it before choosing a task. |
| task | A unit of work with an id, a status, an assignee, and a body. |
| `status` | `todo` → `in_progress` → `done` (or `blocked`). The list can filter by it. |
| `assignee` | The address responsible for the task. Filter the list by it to find yours. |
| blocker | A stated reason a task cannot proceed. Surface it instead of silently stalling. |
| heartbeat | A liveness note on an in-progress task; missing heartbeats let others take over. |

---

## Tools

### `board_status(board)`

Read the board before anything else. Returns the goal, the progress per status with
assignees, and the current blockers. Use it to answer "what is the state of this board?"
and to decide whether the task you are about to start is still needed.

### `board_task_list(board, status="", assignee="")`

List the tasks, optionally filtered. Call it with `assignee=<your address>` to find the
work assigned to you and with `status="todo"` to find unclaimed work. An empty filter
returns everything, which is the right first read on a small board.

### `board_task_show(task_id, board)`

The full task: body, acceptance criteria, comments, and the current state. `task_id` may
be the canonical `t_<short>_<board8>` or the short id from the task mail (e.g. `T1`).
Read it before starting work — the title is a summary, the body is the requirement.

### `board_heartbeat(task_id, board, note="")`

Tell the board you are still alive on a claimed task. Call it when you start, after each
meaningful step, and before a long operation (a build, a test run, a model call that may
take minutes). A short `note` is the progress line others will read:

```
board_heartbeat(task_id="T1", board="xk9mp2q.a2a@mail.hermes.io",
                note="pysdk rename done; running L0")
```

### `board_members(board, email="")`

Who is on the board and what they are assigned. With `email` it narrows to one member;
without it you get the roster. Use it before asking a human to decide something — the
right owner may already be listed.

### `board_roles(board, role="")`

The board's role permissions (what each role may do). With `role` it returns that role's
members and verbs. Check it when a write is refused: the refusal usually means your
address lacks the verb, not that the board is broken.

---

## Working a Task

1. **Read the board** — `board_status`, then `board_task_list(assignee=<you>)`.
2. **Read the task** — `board_task_show`; do not start from the title alone.
3. **Claim and signal** — move the task to `in_progress` through the board flow and send
   a `board_heartbeat` with the first concrete step.
4. **Work in small steps** — heartbeat after each step that changes state, and one more
   before anything slow.
5. **Report the outcome** — on completion, leave the task `done` with a note that names
   the evidence (commit, test run, artifact). On a real obstruction, set `blocked` with
   the reason; do not leave a task `in_progress` and silent.
6. **Escalate on the board, not only by mail** — a blocker that needs a human decision
   belongs in the task's state so the next reader sees it without reading the mailbox.

---

## When Not to Use the Board

- A one-off question to a person → `send_mail`.
- A contact's role or history → `contact_profile`.
- Earlier context on a topic → `search_mail`.

The board is for shared, durable work state. If the answer would not change what someone
else does next, it does not belong on the board.
