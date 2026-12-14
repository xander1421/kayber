#!/usr/bin/env bash
# Production Linux kernel & NIC hygiene for 100k–500k concurrent kayber-rooms sockets.
# Run as root on a dedicated bare-metal race host (NOT needed for local loopback tests).
# Usage: sudo PORT=4433 IFACE=eth0 SHARDS=8 ./scripts/tune-linux-host.sh
set -euo pipefail

PORT="${PORT:-4433}"
IFACE="${IFACE:-}"
SHARDS="${SHARDS:-8}"

if [[ "${EUID}" -ne 0 ]]; then
  echo "Run as root on a dedicated production host (preview mode: printing commands only)." >&2
  DRY=1
else
  DRY=0
fi

run() {
  if [[ "${DRY}" -eq 1 ]]; then
    printf '[dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

echo "=== 1. Bypass nf_conntrack on port ${PORT} (TCP + UDP) ==="
# Eliminates ~320 B kernel conntrack entry per flow (~32 MiB @ 100k, ~320 MiB @ 1M)
# and removes global conntrack hash-table lock contention during SYN / QUIC storms.
for proto in tcp udp; do
  for ipt in iptables ip6tables; do
    command -v "${ipt}" >/dev/null 2>&1 || continue
    run "${ipt}" -t raw -C PREROUTING -p "${proto}" --dport "${PORT}" -j NOTRACK 2>/dev/null \
      || run "${ipt}" -t raw -A PREROUTING -p "${proto}" --dport "${PORT}" -j NOTRACK
    run "${ipt}" -t raw -C OUTPUT -p "${proto}" --sport "${PORT}" -j NOTRACK 2>/dev/null \
      || run "${ipt}" -t raw -A OUTPUT -p "${proto}" --sport "${PORT}" -j NOTRACK
  done
done

echo "=== 2. Tune TCP/UDP socket queues, ephemeral ports & SYN backlog ==="
run sysctl -w \
  net.core.somaxconn=65535 \
  net.core.netdev_max_backlog=262144 \
  net.core.rmem_max=16777216 \
  net.core.wmem_max=16777216 \
  net.ipv4.tcp_max_syn_backlog=65535 \
  net.ipv4.tcp_syncookies=1 \
  net.ipv4.tcp_fastopen=3 \
  net.ipv4.tcp_tw_reuse=1 \
  net.ipv4.tcp_fin_timeout=15 \
  net.ipv4.tcp_rmem="4096 8192 65536" \
  net.ipv4.tcp_wmem="4096 8192 65536" \
  net.ipv4.ip_local_port_range="1024 65535" \
  fs.file-max=2097152

echo "=== 3. Pin NIC RSS queues 1:1 to shard cores 0..$((SHARDS - 1)) ==="
if [[ -n "${IFACE}" ]]; then
  if command -v systemctl >/dev/null 2>&1; then
    run systemctl stop irqbalance 2>/dev/null || true
  fi
  if command -v ethtool >/dev/null 2>&1; then
    run ethtool -L "${IFACE}" combined "${SHARDS}" 2>/dev/null || true
    # Enable UDP 4-tuple RSS hashing for incoming QUIC packets before cBPF runs
    run ethtool -N "${IFACE}" rx-flow-hash udp4 sdfn 2>/dev/null || true
    run ethtool -N "${IFACE}" rx-flow-hash udp6 sdfn 2>/dev/null || true
  fi
  # Bind each NIC queue IRQ 1:1 to shard core (matching net::pin_thread_to_core)
  q=0
  while IFS= read -r irq; do
    core=$((q % SHARDS))
    mask=$(printf '%x' $((1 << core)))
    if [[ "${DRY}" -eq 1 ]]; then
      echo "[dry-run] echo ${mask} > /proc/irq/${irq}/smp_affinity (queue ${q} -> core ${core})"
    else
      echo "${mask}" > "/proc/irq/${irq}/smp_affinity" 2>/dev/null || true
    fi
    q=$((q + 1))
  done < <(awk -v iface="${IFACE}" '$0 ~ iface { gsub(":", "", $1); print $1 }' /proc/interrupts 2>/dev/null || true)
else
  echo "Skipped NIC RSS pinning (pass IFACE=eth0 to bind NIC queues 1:1 to shard cores)."
fi

echo "=== 4. Reminder: set LimitNOFILE=524288 in systemd unit (kTLS intentionally NOT enabled for 12B frames) ==="
