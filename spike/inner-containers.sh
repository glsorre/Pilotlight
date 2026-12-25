#!/bin/sh
# Spike for issue #87. Run on a Linux host, as the account that Pilotlight uses, without sudo.
# It looks for Docker and Podman inside the running containers, from the outside, in two ways. It
# enters only containers where it sees one, and only lists there. It reads no command lines, and
# starts, stops and changes no container. The output has the names of your containers.
# Usage: sh inner-containers.sh
set -u
user_run=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
bus=${DBUS_SESSION_BUS_ADDRESS:-unix:path=$user_run/bus}
LOCAL_FOLDER=devcontainer.local_folder

# `comm` of a process. "podman pause" and "catatonit" are Podman's pause process, but catatonit is also
# the first process of a container that was started with --init.
is_tool() {
  case $1 in
    dockerd | conmon | conmonrs | catatonit | "podman pause") return 0 ;;
    *) return 1 ;;
  esac
}

now() { date +%s%3N; }

is_alive() {
  pid=$(cat "$1" 2>/dev/null) && [ -n "$pid" ] || return 1
  name=$(cat "/proc/$pid/comm" 2>/dev/null) || return 1
  shift
  for expected; do [ "$name" = "$expected" ] && return 0; done
  return 1
}

# Runs in the container. $1: the names seen from the outside, separated by commas.
# shellcheck disable=SC2016
INSIDE='
limit() { if command -v timeout >/dev/null; then timeout 10 "$@"; else "$@"; fi; }
tools() {
  for p in /proc/[0-9]*; do
    name=$(cat "$p/comm" 2>/dev/null) || continue
    case $name in
      dockerd | conmon | conmonrs | catatonit | "podman pause")
        echo "    process: $name, uid $(stat -c %u "$p" 2>/dev/null)" ;;
    esac
  done
}
own_run=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
own_pause() {
  for file in "$own_run/libpod/tmp/pause.pid" "/tmp/storage-run-$(id -u)/libpod/tmp/pause.pid"; do
    pid=$(cat "$file" 2>/dev/null) || continue
    case $(cat "/proc/${pid:-none}/comm" 2>/dev/null) in catatonit | "podman pause" | podman) return 0 ;; esac
  done
  return 1
}
echo "    user: $(id -un 2>/dev/null) ($(id -u)), groups: $(id -Gn 2>/dev/null), XDG_RUNTIME_DIR: ${XDG_RUNTIME_DIR:-not set}"
tools
case ,$1, in *,dockerd,*)
  for run in /run /var/run "$own_run"; do
    [ -S "$run/docker.sock" ] || continue
    pid=$(cat "$run/docker.pid" 2>/dev/null)
    echo "    $run/docker.sock: docker.pid is ${pid:-missing}, its process is $(cat "/proc/${pid:-none}/comm" 2>/dev/null || echo unknown)"
    limit docker --config /nonexistent --host "unix://$run/docker.sock" ps --all --format "      {{.Names}}: {{.Status}}" 2>&1
    echo "    docker ps: exit $?"
  done ;;
esac
case ,$1, in *,conmon,* | *,conmonrs,* | *,catatonit,* | *,"podman pause",*)
  for file in "$own_run/libpod/tmp/pause.pid" "/tmp/storage-run-$(id -u)/libpod/tmp/pause.pid"; do
    if [ -f "$file" ]; then echo "    pause.pid: $file"; fi
  done
  if ! command -v podman >/dev/null; then
    echo "    no podman program"
  elif ! tools | grep -qE "process: (conmon|conmonrs|podman pause), uid $(id -u)\$" && ! own_pause; then
    # The first podman ps of a user creates a process.
    echo "    no Podman process of this user, podman ps not run"
  else
    limit podman --remote=false ps --all --format "      {{.Names}}: {{.Status}}" 2>&1
    echo "    podman ps: exit $?. Processes after it:"
    tools
  fi ;;
esac
'

# The first container id in the cgroup of a process is the outermost container.
echo "== Way 1: /proc of the host"
start=$(now)
seen=
for p in /proc/[0-9]*; do
  name=$(cat "$p/comm" 2>/dev/null) || continue
  is_tool "$name" || continue
  group=$(cat "$p/cgroup" 2>/dev/null)
  case $group in
    # Podman's own conmon for a container of the host. It runs outside the container.
    *libpod-conmon-*) id=$(printf '%s\n' "$group" | sed 's/libpod-conmon-[0-9a-f]*//' | grep -oE '[0-9a-f]{64}' | head -n 1) ;;
    *) id=$(printf '%s\n' "$group" | grep -oE '[0-9a-f]{64}' | head -n 1) ;;
  esac
  seen="$seen$name in ${id:-no container}
    $group
"
done
printf '%s' "$seen"
echo "took $(($(now) - start)) ms"

look() {
  title=$1
  shift
  # From here, "$@" is the tool with its options.
  echo
  echo "== Way 2: $title, version $(timeout 10 "$@" version --format '{{.Client.Version}}' 2>&1 | tail -n 1)"
  ids=$(timeout 10 "$@" ps --quiet --no-trunc 2>&1) || { echo "not available: $ids"; return; }
  for id in $ids; do
    echo
    timeout 10 "$@" container inspect --format \
      "{{.Name}} {{.Id}}, default user \"{{.Config.User}}\", privileged {{.HostConfig.Privileged}}" "$id"
    start=$(now)
    case $title in
      # With flags of ps, Podman can run ps inside the container. With its own column names it does not.
      Podman) top=$(timeout 10 "$@" top "$id" comm 2>&1) ;;
      *) top=$(timeout 10 "$@" top "$id" -eo pid,comm 2>&1) ;;
    esac
    status=$?
    echo "  top: exit $status, $(($(now) - start)) ms"
    if [ "$status" -ne 0 ]; then printf '%s\n' "$top" | tail -n 3; continue; fi
    names=$(printf '%s\n' "$top" | sed -E '1d; s/^ *[0-9]+ +//; s/ +$//' |
      grep -xE 'dockerd|conmon|conmonrs|catatonit|podman pause' | sort -u | paste -sd, -)
    if [ -z "$names" ]; then echo "  no tool seen, not entered"; continue; fi
    echo "  seen: $names"
    folder=$(timeout 10 "$@" container inspect --format "{{index .Config.Labels \"$LOCAL_FOLDER\"}}" "$id")
    user=
    if [ -n "$folder" ]; then
      user=$(timeout 10 "$@" container inspect --format '{{index .Config.Labels "devcontainer.metadata"}}' "$id" |
        grep -oE '"remoteUser": *"[A-Za-z0-9_.:-]+"' | tail -n 1 | sed 's/.*: *"//; s/"$//')
      if [ -z "$user" ]; then echo "  dev container without remoteUser, not entered"; continue; fi
      echo "  dev container, remoteUser $user"
    fi
    timeout 30 "$@" exec ${user:+--user "$user"} "$id" sh -c "$INSIDE" sh "$names" 2>&1
    echo "  exec: exit $?"
  done
}

# Asking a tool that does not run can start it.
found=
if is_alive /run/docker.pid dockerd; then
  found=1
  look Docker env -u DOCKER_CONTEXT docker --config /nonexistent --host unix:///run/docker.sock
fi
if is_alive "$user_run/docker.pid" dockerd; then
  found=1
  look "Rootless Docker" env -u DOCKER_CONTEXT docker --config /nonexistent --host "unix://$user_run/docker.sock"
fi
if is_alive "$user_run/libpod/tmp/pause.pid" catatonit "podman pause" podman; then
  found=1
  look Podman env -u CONTAINER_HOST DBUS_SESSION_BUS_ADDRESS="$bus" podman --remote=false
fi
if [ -z "$found" ]; then echo; echo "Neither Docker nor Podman runs on this host."; fi
