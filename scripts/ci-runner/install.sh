#!/usr/bin/env bash
# Installs (or updates) the foreman-local GitHub Actions runner on this Linux machine,
# as a systemd --user service. No sudo. Run it from any checkout:
#   bash scripts/ci-runner/install.sh            install or update
#   bash scripts/ci-runner/install.sh --remove   stop, unregister and delete it
#
# What you get:
#   - the runner in ~/.local/share/foreman-ci-runner, registered to Hellsparks/Foreman
#     with the label foreman-local (ci.yml sends only the owner's own runs there);
#   - a job-started hook that refuses any job that isn't the owner's own push, manual
#     run or same-repo pull request, whatever the workflow file says;
#   - its own rustup/cargo homes and a cargo target dir outside the checkout, so the
#     build cache stays warm and your own toolchain is never touched;
#   - a sandbox: jobs see an empty home (no ~/.ssh, no gh login), no sudo, nice 19 and
#     idle I/O, so CI never starves the desktop;
#   - a job-completed hook that wipes the cargo target dir past 30 GB and old logs;
#   - the repo variable LOCAL_CI set to "on" while the service runs and "off" when it
#     stops, so CI falls back to GitHub's runners while this machine is off.
set -euo pipefail

REPO="Hellsparks/Foreman"
LABEL="foreman-local"
ROOT="$HOME/.local/share/foreman-ci-runner"
UNIT="foreman-ci-runner.service"
UNIT_DIR="$HOME/.config/systemd/user"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ "${1:-}" == "--remove" ]]; then
  systemctl --user disable --now "$UNIT" 2>/dev/null || true
  if [[ -f "$ROOT/.runner" ]]; then
    token=$(gh api -X POST "repos/$REPO/actions/runners/remove-token" --jq .token)
    (cd "$ROOT" && ./config.sh remove --token "$token")
  fi
  gh variable set LOCAL_CI --repo "$REPO" --body off
  rm -f "$UNIT_DIR/$UNIT"
  systemctl --user daemon-reload
  rm -rf -- "$ROOT"
  echo "foreman-local runner removed"
  exit 0
fi

for tool in gh jq curl sha256sum tar systemctl; do
  command -v "$tool" >/dev/null || { echo "missing: $tool" >&2; exit 1; }
done

mkdir -p "$ROOT"/{hooks,home,cache,cargo,rustup}

# 1. Runner binaries: latest release, checked against the SHA-256 in its release notes.
if [[ ! -x "$ROOT/config.sh" ]]; then
  tag=$(gh api repos/actions/runner/releases/latest --jq .tag_name)
  ver="${tag#v}"
  file="actions-runner-linux-x64-$ver.tar.gz"
  want=$(gh api repos/actions/runner/releases/latest --jq .body |
    grep -o "<!-- BEGIN SHA linux-x64 -->[0-9a-f]*" | grep -o "[0-9a-f]\{64\}")
  curl -fsSL -o "$ROOT/$file" "https://github.com/actions/runner/releases/download/$tag/$file"
  echo "$want  $ROOT/$file" | sha256sum -c -
  tar xzf "$ROOT/$file" -C "$ROOT"
  rm -f "$ROOT/$file"
fi

# The service entry point; the runner's own svc.sh copies it the same way.
install -m 755 "$ROOT/bin/runsvc.sh" "$ROOT/runsvc.sh"

# 2. Hooks: copied out of the checkout so a pull request can't change them.
install -m 755 "$HERE/job-started.sh" "$ROOT/hooks/job-started.sh"
install -m 755 "$HERE/job-completed.sh" "$ROOT/hooks/job-completed.sh"

# 3. Register once (the token is short-lived and never written to disk by us).
if [[ ! -f "$ROOT/.runner" ]]; then
  token=$(gh api -X POST "repos/$REPO/actions/runners/registration-token" --jq .token)
  (cd "$ROOT" && ./config.sh --unattended --replace \
    --url "https://github.com/$REPO" --token "$token" \
    --name "$LABEL-$(hostname)" --labels "$LABEL" --work _work)
fi

# 4. Environment every job gets (the runner reads .env from its folder).
cat >"$ROOT/.env" <<EOF
LANG=C.UTF-8
HOME=$ROOT/home
CARGO_HOME=$ROOT/cargo
RUSTUP_HOME=$ROOT/rustup
CARGO_TARGET_DIR=$ROOT/cache/target
npm_config_cache=$ROOT/cache/npm
ACTIONS_RUNNER_HOOK_JOB_STARTED=$ROOT/hooks/job-started.sh
ACTIONS_RUNNER_HOOK_JOB_COMPLETED=$ROOT/hooks/job-completed.sh
EOF
echo "$ROOT/cargo/bin:/usr/local/bin:/usr/bin:/bin" >"$ROOT/.path"

# 5. The service. ProtectHome=tmpfs hides the real home; only the runner folder is
# mounted back. "+" runs the LOCAL_CI switch outside the sandbox (it needs your gh login).
mkdir -p "$UNIT_DIR"
cat >"$UNIT_DIR/$UNIT" <<EOF
[Unit]
Description=GitHub Actions runner for $REPO (label $LABEL)
After=network-online.target
Wants=network-online.target

[Service]
WorkingDirectory=$ROOT
ExecStart=$ROOT/runsvc.sh
ExecStartPost=-+/usr/bin/env HOME=$HOME /usr/bin/gh variable set LOCAL_CI --repo $REPO --body on
ExecStopPost=-+/usr/bin/env HOME=$HOME /usr/bin/gh variable set LOCAL_CI --repo $REPO --body off
Environment=HOME=$ROOT/home
KillMode=process
KillSignal=SIGTERM
TimeoutStopSec=5min
Restart=on-failure
RestartSec=30
Nice=19
IOSchedulingClass=idle
CPUWeight=20
ProtectHome=tmpfs
BindPaths=$ROOT
PrivateTmp=yes
NoNewPrivileges=yes

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
systemctl --user enable "$UNIT"
systemctl --user restart "$UNIT"
sleep 5
systemctl --user --no-pager status "$UNIT" | head -n 12
gh api "repos/$REPO/actions/runners" --jq '.runners[] | "\(.name) \(.status) \([.labels[].name] | join(","))"'
gh variable list --repo "$REPO"
