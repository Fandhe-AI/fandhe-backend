#!/usr/bin/env bash
# softirq 時間の計上先を推し量る証拠（カーネル設定と cmdline）を 1 行で返す。source して使う。
# 証拠であって判定ではない（TSC 不安定による実行時の無効化は判定できない）。常に 0 で返す。

# irq_time_accounting_evidence <kernel_release> <boot_dir> <proc_root>
# 出力例: "CONFIG_IRQ_TIME_ACCOUNTING=y; tsc=noirqtime: なし"。両方読めなければ空文字。片方だけ読めたときは読めない側を「不明」と記す。
irq_time_accounting_evidence() {
    local rel="$1" boot="$2" proc="$3" cfg="" cfg_line="" cmdline="" cmd_ok=0 state noirq
    case "${rel}" in
        "" | *[!A-Za-z0-9._+-]*) rel="" ;;
    esac
    if [ -n "${rel}" ] && [ -r "${boot}/config-${rel}" ]; then
        cfg="$(cat "${boot}/config-${rel}" 2>/dev/null || true)"
    elif [ -r "${proc}/config.gz" ]; then
        cfg="$(gzip -dc "${proc}/config.gz" 2>/dev/null || true)"
    fi
    if [ -r "${proc}/cmdline" ]; then
        cmd_ok=1
        cmdline="$(tr '\0' '\n' <"${proc}/cmdline" 2>/dev/null | tr ' ' '\n' || true)"
    fi
    if [ -z "${cfg}" ] && [ "${cmd_ok}" -eq 0 ]; then
        return 0
    fi
    if [ -z "${cfg}" ]; then
        state="CONFIG_IRQ_TIME_ACCOUNTING: 不明（config を読めない）"
    else
        cfg_line="$(printf '%s\n' "${cfg}" | grep -E '^(# )?CONFIG_IRQ_TIME_ACCOUNTING([= ]|$)' | head -n1 || true)"
        case "${cfg_line}" in
            "CONFIG_IRQ_TIME_ACCOUNTING=y") state="CONFIG_IRQ_TIME_ACCOUNTING=y" ;;
            "# CONFIG_IRQ_TIME_ACCOUNTING is not set") state="CONFIG_IRQ_TIME_ACCOUNTING=n（not set）" ;;
            *) state="CONFIG_IRQ_TIME_ACCOUNTING: 設定行なし" ;;
        esac
    fi
    if [ "${cmd_ok}" -eq 0 ]; then
        noirq="不明（cmdline を読めない）"
    elif printf '%s\n' "${cmdline}" | grep -qx 'tsc=noirqtime'; then noirq="あり"; else noirq="なし"; fi
    printf '%s; tsc=noirqtime: %s\n' "${state}" "${noirq}"
    return 0
}
