_dircmp() {
    local cur prev words cword
    _init_completion || return

    local subcmd=""
    local i
    for ((i = 1; i < cword; i++)); do
        case "${words[i]}" in
            --ignore|--format|--only) ((i++)) ;;
            diff|check) subcmd="${words[i]}"; break ;;
        esac
    done

    case "$prev" in
        --format)
            COMPREPLY=($(compgen -W "tree flat json" -- "$cur"))
            return ;;
        --only)
            COMPREPLY=($(compgen -W "modified left-only right-only" -- "$cur"))
            return ;;
        --ignore)
            return ;;
    esac

    if [[ "$cur" == -* ]]; then
        local opts="--help --version --no-ignore --ignore --follow-symlinks"
        case "$subcmd" in
            diff)  opts="$opts --format --only --stat --side-by-side" ;;
            check) opts="$opts --stat" ;;
        esac
        COMPREPLY=($(compgen -W "$opts" -- "$cur"))
        return
    fi

    if [[ -z "$subcmd" ]]; then
        COMPREPLY=($(compgen -W "diff check completions" -- "$cur"))
        COMPREPLY+=($(compgen -d -- "$cur"))
    else
        COMPREPLY=($(compgen -d -- "$cur"))
    fi
}

complete -o filenames -F _dircmp dircmp
