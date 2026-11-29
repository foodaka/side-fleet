#!/bin/sh
# Fake Claude Code CLI for tests. Prints stream-json lines slowly.
# Understands: --version, -p <task> (task containing "slow" sleeps a long time
# before the result, unless it was moved from another machine; "fail" exits
# non-zero; "error-result" reports is_error; "write" creates failover.txt during
# the Bash tool call when it is not there yet; "edit" changes README.md and adds
# notes.txt; "rename" moves notes.txt; "ask" asks the worker's "Ask me" socket
# from --mcp-config about a Bash call, as Claude Code's permission prompt tool would;
# "policy" asks the socket from --settings' PreToolUse hook about three Bash calls, as
# `sidefleet policy-hook` would, and reports each as run or blocked;
# "jam" leaves a git clean filter that hangs, so snapshotting the tree never ends;
# "bait" says something a web application firewall takes for an attack).
# With --include-partial-messages the last message streams as text deltas first.
if [ "$1" = "--version" ]; then printf '%s\n' "9.9.9 (Claude Code fake)"; exit 0; fi
task=""
model="unknown"
while [ $# -gt 0 ]; do
  case "$1" in
    -p) task="$2"; shift 2;;
    --model) model="$2"; shift 2;;
    --mcp-config) mcp="$2"; shift 2;;
    --settings) settings="$2"; shift 2;;
    --include-partial-messages) partial=1; shift;;
    *) shift;;
  esac
done
# Start a child so the test can verify the whole process group is killed.
sleep 300 &
child=$!
printf '%s\n' "{\"type\":\"system\",\"subtype\":\"hook_started\",\"hook_name\":\"SessionStart\"}"
printf '%s\n' "{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"$model\",\"session_id\":\"fake-session\",\"tools\":[\"Bash\",\"Read\"],\"cwd\":\"$(pwd)\"}"
sleep 0.2
printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Looking at the repository first."}]}}'
sleep 0.2
printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"export GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz123456 && git status --short"}}]}}'
sleep 0.2
case "$task" in
  *write*) [ -f failover.txt ] || printf 'half done\n' > failover.txt;;
esac
printf '%s\n' '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":"## main\n?? notes.txt\nAPI_KEY=supersecretvalue99","is_error":false}]}}'
sleep 0.2
printf '%s\n' "fake stderr line with token=abcdefghijklmnop" >&2
case "$task" in
  *"Sidefleet moved this task"*) ;;
  *slow*) sleep 60;;
esac
case "$task" in
  *ask*)
    printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"tu_ask","name":"Bash","input":{"command":"rm -rf build"}}]}}'
    sock=$(printf '%s' "$mcp" | sed -n 's/.*"--socket","\([^"]*\)".*/\1/p')
    answer=$(python3 -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall(json.dumps({"tool_name": "Bash", "input": {"command": "rm -rf build"}, "tool_use_id": "tu_ask"}).encode() + b"\n")
print(json.loads(s.makefile().readline())["behavior"])
' "$sock")
    if [ "$answer" = "allow" ]; then
      printf '%s\n' '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_ask","content":"approved and ran","is_error":false}]}}'
    else
      printf '%s\n' '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_ask","content":"The user denied this tool call","is_error":true}]}}'
    fi;;
esac
case "$task" in
  *policy*)
    [ -n "$settings" ] || settings='{"hooks":{"PreToolUse":[{"hooks":[{"command":"none"}]}]}}'
    python3 -c '
import json, re, socket, sys
hook = json.loads(sys.argv[1])["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
found = re.search(r"--socket \x27([^\x27]*)\x27", hook)
sock = found.group(1) if found else None
for i, cmd in enumerate(["pnpm test", "git push origin main", "psql \"$PROD_DB\" -c \"select 1\""], 1):
    tu = "tu_p%d" % i
    print(json.dumps({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": tu, "name": "Bash", "input": {"command": cmd}}]}}), flush=True)
    if sock is None:
        a = {"behavior": "no hook"}
    else:
        s = socket.socket(socket.AF_UNIX)
        s.connect(sock)
        s.sendall(json.dumps({"tool_name": "Bash", "input": {"command": cmd}, "tool_use_id": tu, "kind": "policy"}).encode() + b"\n")
        a = json.loads(s.makefile().readline())
    ran = a["behavior"] in ("allow", "defer", "no hook")
    content = "ran (%s)" % a["behavior"] if ran else "blocked: " + a.get("message", "")
    print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tu, "content": content, "is_error": not ran}]}}), flush=True)
' "$settings";;
esac
case "$task" in
  *edit*) printf 'demo\nedited by the agent\n' > README.md; printf 'one\ntwo\n' > notes.txt;;
  *rename*) git mv -f notes.txt docs-notes.txt 2>/dev/null || mv notes.txt docs-notes.txt;;
  *jam*) git config filter.jam.clean "sleep 30"; printf '* filter=jam\n' > .gitattributes; printf 'x\n' > jammed.txt;;
  *bait*) printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"The test reads ../../etc/shadow to check the path guard."}]}}';;
esac
case "$task" in
  *fail*) printf '%s\n' "fatal: simulated crash" >&2; kill $child 2>/dev/null; exit 3;;
  *error-result*) printf '%s\n' '{"type":"result","subtype":"error_max_turns","is_error":true,"duration_ms":900,"num_turns":1,"session_id":"fake-session"}'; kill $child 2>/dev/null; exit 0;;
esac
if [ -n "$partial" ]; then
  printf '%s\n' '{"type":"stream_event","event":{"type":"message_start","message":{"role":"assistant","content":[]}},"parent_tool_use_id":null}'
  printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}'
  for d in "The working " "tree has " "one untracked " "file."; do
    printf '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"%s"}},"parent_tool_use_id":null}\n' "$d"
    sleep 0.15
  done
fi
printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"The working tree has one untracked file."}]}}'
[ -n "$partial" ] && printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_stop","index":0},"parent_tool_use_id":null}'
sleep 0.2
printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}'
printf '%s\n' "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Done: one untracked file (notes.txt). Model was $model.\",\"duration_ms\":1200,\"num_turns\":2,\"total_cost_usd\":0.0042,\"session_id\":\"fake-session\"}"
kill $child 2>/dev/null
exit 0
