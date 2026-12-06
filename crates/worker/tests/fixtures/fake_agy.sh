#!/bin/sh
# Fake Antigravity CLI (`agy`) for tests. Prints `agy -p ... --output-format stream-json`
# lines (shapes from Antigravity's headless mode docs). The final response echoes the
# task, the conversation it resumed, the model and the mode flags. A task containing
# "fail" ends with an ERROR result and exit 1; "signed out" with Antigravity's
# authentication error before any step; "refused" with the notice headless mode prints when
# it refuses a tool it can't ask about, and an empty response ("refused, then answered"
# adds a reply); "hooks" with the workspace's .agents/hooks.json as the response.
case "$1" in
  --version) printf '%s\n' "agy 1.5.20"; exit 0;;
  models) printf '%s\n' "gemini-4-neon-high   Gemini 4 Neon (High)" "gemini-4-neon-low    Gemini 4 Neon (Low)" "gemini-3.8-flash-medium Gemini 3.8 Flash (Medium)"; exit 0;;
esac
conv="11111111-2222-3333-4444-555555555555"
task="" model="" flags=""
while [ $# -gt 0 ]; do
  case "$1" in
    -p) task="$2"; shift 2;;
    --conversation) conv="$2"; shift 2;;
    --model) model="$2"; shift 2;;
    --mode) flags="$flags mode=$2"; shift 2;;
    --dangerously-skip-permissions) flags="$flags skip"; shift;;
    *) shift;;
  esac
done
esc() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'; }
c="\"conversation_id\":\"$conv\""
case "$task" in
  *"signed out"*)
    printf '%s\n' "{\"event\":\"result\",\"result\":{\"conversation_id\":\"\",\"status\":\"ERROR\",\"response\":\"\",\"error\":\"authentication required\",\"duration_seconds\":0,\"num_turns\":0}}"
    exit 1;;
esac
printf '%s\n' "{\"event\":\"init\",$c,\"init\":{\"cwd\":\"$(pwd)\",\"tools\":[\"run_command\",\"read_file\"],\"permission_mode\":\"request-review\"}}"
printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{$c,\"step_index\":0,\"state\":\"DONE\",\"step_type\":\"user_input\"}}"
sleep 0.1
printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{$c,\"step_index\":2,\"state\":\"DONE\",\"step_type\":\"tool\",\"tool_name\":\"run_command\",\"tool_info\":{\"name\":\"run_command\",\"parameters\":{\"CommandLine\":\"git status --short\"},\"output\":\"?? notes.txt\\r\\n\"}}}"
notice='jetski: no output produced - a tool required the "command" permission that headless mode cannot prompt for, so it was auto-denied. Add an allow-rule under permissions.allow in settings.json (e.g. command(<target>)). Alternatively, re-run with --dangerously-skip-permissions to auto-approve all tools.'
case "$task" in
  *"refused, then answered"*)
    printf '%s\n' "$notice" >&2
    printf '%s\n' "{\"event\":\"result\",\"result\":{$c,\"status\":\"SUCCESS\",\"response\":\"I could not run the tests, here is the patch.\\n\",\"duration_seconds\":1,\"num_turns\":1}}"
    exit 0;;
  *refused*)
    printf '%s\n' "$notice" >&2
    printf '%s\n' "{\"event\":\"result\",\"result\":{$c,\"status\":\"SUCCESS\",\"response\":\"\",\"duration_seconds\":1,\"num_turns\":1}}"
    exit 0;;
  *hooks*)
    hooks=$(tr -d '\n' < .agents/hooks.json 2>/dev/null | sed 's/\\/\\\\/g; s/"/\\"/g')
    printf '%s\n' "{\"event\":\"result\",\"result\":{$c,\"status\":\"SUCCESS\",\"response\":\"$hooks\",\"duration_seconds\":1,\"num_turns\":1}}"
    exit 0;;
  *fail*)
    printf '%s\n' "{\"event\":\"result\",\"result\":{$c,\"status\":\"ERROR\",\"response\":\"\",\"error\":\"simulated model error\",\"duration_seconds\":0.4,\"num_turns\":1}}"
    exit 1;;
esac
text="task=$task model=$model$flags"
printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{$c,\"step_index\":3,\"state\":\"ACTIVE\",\"step_type\":\"agent_response\",\"text_delta\":\"task=\"}}"
printf '%s\n' "{\"event\":\"step_update\",\"step_update\":{$c,\"step_index\":3,\"state\":\"DONE\",\"step_type\":\"agent_response\",\"text_delta\":\"$(esc "${text#task=}")\",\"usage\":{\"input_tokens\":900,\"output_tokens\":40,\"thinking_tokens\":0,\"cache_read_tokens\":9000,\"total_tokens\":940}}}"
printf '%s\n' "{\"event\":\"result\",\"result\":{$c,\"status\":\"SUCCESS\",\"response\":\"$(esc "$text")\\n\",\"duration_seconds\":1.5,\"num_turns\":1,\"usage\":{\"input_tokens\":900,\"output_tokens\":40,\"thinking_tokens\":0,\"cache_read_tokens\":9000,\"total_tokens\":940}}}"
exit 0
