# Web onboarding for agent files: review

## What this review is based on

- **The spec wasn't available.** `docs/specs/sidefleet-init.md` and `crates/cli/templates/init/` aren't in this worktree, and the message with the pasted section was cut from the thread. I reviewed against the checklist in the request and `sidefleet-init-WEB-NOTES.md`.
- **Nothing was run.** `node` needs approval here and `web/node_modules` isn't installed. The check, the build, the tests and both browser flows need another run. There are 18 tests now, up from 14.
- **The mock API may need a change.** The pull request watcher now reads `GET /v1/runs/:root/thread` instead of `GET /v1/runs/:id`. The mock has to list the follow-up run there, with `kind` and `status`.

## Found and fixed

### Prompts (`agentFiles.ts`)

| Found | Now |
| --- | --- |
| The existing-repo prompt named seven files with no structure, so the agent would make one up. | Both flows share one set of 12 starting files, written out in full. |
| The setup agent was given the first brief and never told not to do it, while a second task did the same work. | It's told to save the brief only. |
| Nothing said which answer goes in which file. | Each built-in question says where its answer goes. Answers are quoted, so a heading in one can't pass as part of the task. |
| In plan mode an agent can put its answer in a plan, where the page can't read it. | The survey says not to write a plan and to end the reply with the JSON. It also covers agents that can't run git in plan mode. |
| Conflicts shown to the person weren't passed to the step that writes them down. | They're passed along. The agent leaves them out of the other files. |
| Nothing covered a file that has to be left alone but needs a new line, such as an existing `AGENTS.md`. | The agent puts those lines in its reply. |
| Citations had no exact form, and no rule for a line without a source. | There's an example line. A line without a source is left out. |
| Nothing kept secrets, or names and emails from git history, out of the files. | Both are ruled out. |

### Pull request watcher (`agentFiles.svelte.ts`)

- **It could never fire.** It forgot the run before asking for the pull request, so one network error or plan limit lost it. It now forgets the run only after the request works, and retries errors that pass.
- **Switching org lost it.** The run came back as not found and was dropped. Each run now remembers its org.
- **Two tabs could ask twice or erase each other's runs.** The list is read from storage every time, and the thread is checked for an earlier pull request run first. The server also refuses a second request while the first is running.
- **Polling had no end.** Runs are dropped after 7 days, and aren't polled while the task list shows the thread going.

### Existing-repo dialog (`AddAgentFiles.svelte`)

- **"Watch the task" ended the flow.** It closed the dialog and the questions could never be reached. Closing now keeps everything, a toast says when the questions are ready, and choosing "Add agent files…" again resumes, even after a reload (typed answers don't survive a reload).
- The close button worked during a request and could orphan the task. It's hidden until the request ends.
- A failed survey could show an internal reason such as "worker lost". It now shows the error, with a link to the task.
- "Cancel" on the questions is now "Start over", since closing no longer loses anything.

### New project dialog (`NewProject.svelte`)

- Closing during a clone lost the interview. A toast now leads back to it, and a failure shows as a toast too.
- Closing by accident lost up to 10 answers. They're kept until the next time the dialog opens.
- The preview and the prompt could name different project pages (`a'b c` gave `ab-c` and `a-b-c`). Both use the folder name.
- Clicking the mode already selected reset the switch.
- The dialog could be taller than a phone screen. It scrolls now.

### Interview (`AgentFilesInterview.svelte`)

- "Skip" erased what was typed. "Answer" brings it back.
- Keyboard focus was lost on Skip, Answer and step changes, and Tab reached Skip before its box.

Also removed: unused exports and a loop in `formatAnswers` that never ran.

`RunList.svelte`, `state.svelte.ts` and `+layout.svelte` needed no changes.

## For Mark to decide

1. **Do the starting files match the CLI's templates?** Compare `starterFiles()` in `agentFiles.ts` with `crates/cli/templates/init/`. I kept the headings from Antigravity's prompt and wrote the text between them.
2. **Should personal answers go into a public repo?** The pull request includes `brain/me.md` (name, how you work) and `brain/voice.md`. A warning for repos with a remote, or ignoring those two files in git, would fix it.
3. **Should the server open the pull request?** It only opens while Sidefleet is open in the browser that started the setup. Doing it on the server would remove that limit.
4. **Should the first brief wait for setup?** Both start together, so the brief's agent doesn't have the new files. I left it that way because the request says it starts as its own task.
5. **Mac app.** `CLAUDE.md` wants web changes in `macos/` in the same pull request. I was told not to touch it, so it's still to do or explain.
6. **Test on real agents.** Run the survey once each on Claude Code, Codex, opencode and Antigravity, to see that plan mode returns the JSON.
