#compdef dircmp

_dircmp() {
    local -a subcommands=(
        'diff:Print differences'
        'check:Exit 0 if identical, 1 if different'
        'completions:Print shell completion script'
    )

    local -a global_opts=(
        '(-h --help)'{-h,--help}'[Show help message]'
        '(-v --version)'{-v,--version}'[Show version number]'
        '--no-ignore[Don'"'"'t apply ignore patterns]'
        '*--ignore[Add an ignore pattern]:pattern:'
        '--follow-symlinks[Follow symbolic links as their targets]'
    )

    _arguments -C \
        $global_opts \
        '1:command:->cmd' \
        '*:: :->args'

    case $state in
        cmd)
            _describe 'command' subcommands
            _directories
            ;;
        args)
            case $words[1] in
                diff)
                    _arguments \
                        $global_opts \
                        '--format[Output format]:format:(tree flat json)' \
                        '--only[Filter results]:filter:(modified left-only right-only)' \
                        '--stat[Show only a summary line]' \
                        '--side-by-side[Print left and right in two columns]' \
                        '1:left directory:_directories' \
                        '2:right directory:_directories'
                    ;;
                check)
                    _arguments \
                        $global_opts \
                        '--stat[Print summary line before exiting]' \
                        '1:left directory:_directories' \
                        '2:right directory:_directories'
                    ;;
                completions)
                    _arguments '1:shell:(bash zsh fish)'
                    ;;
                *)
                    _arguments \
                        '1:right directory:_directories' \
                        '2:third directory:_directories'
                    ;;
            esac
            ;;
    esac
}

_dircmp "$@"
