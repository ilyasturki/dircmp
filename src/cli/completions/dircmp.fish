# Fish completions for dircmp

# Disable file completions by default
complete -c dircmp -f

# Helper: detect current subcommand
function __dircmp_has_subcmd
    set -l cmd (commandline -opc)
    for c in $cmd[2..]
        switch $c
            case diff check completions
                return 0
        end
    end
    return 1
end

function __dircmp_subcmd
    set -l cmd (commandline -opc)
    for c in $cmd[2..]
        switch $c
            case diff check completions
                echo $c
                return
        end
    end
end

# Subcommands (only when no subcommand yet)
complete -c dircmp -n 'not __dircmp_has_subcmd' -a diff -d 'Print differences'
complete -c dircmp -n 'not __dircmp_has_subcmd' -a check -d 'Exit 0 if identical, 1 if different'
complete -c dircmp -n 'not __dircmp_has_subcmd' -a completions -d 'Print shell completion script'
complete -c dircmp -n 'not __dircmp_has_subcmd' -F -d 'Directory'

# Global options
complete -c dircmp -s h -l help -d 'Show help message'
complete -c dircmp -s v -l version -d 'Show version number'
complete -c dircmp -l no-ignore -d "Don't apply ignore patterns"
complete -c dircmp -l ignore -x -d 'Add an ignore pattern'
complete -c dircmp -l follow-symlinks -d 'Follow symbolic links as their targets'

# diff options
complete -c dircmp -n '__dircmp_subcmd = diff' -l format -x -a 'tree flat json' -d 'Output format'
complete -c dircmp -n '__dircmp_subcmd = diff' -l only -x -a 'modified left-only right-only' -d 'Filter results'
complete -c dircmp -n '__dircmp_subcmd = diff' -l stat -d 'Show only a summary line'
complete -c dircmp -n '__dircmp_subcmd = diff' -l side-by-side -d 'Print left and right in two columns'

# check options
complete -c dircmp -n '__dircmp_subcmd = check' -l stat -d 'Print summary line before exiting'

# completions argument
complete -c dircmp -n '__dircmp_subcmd = completions' -a 'bash zsh fish' -d 'Shell type'

# Directory completions for positional args (when subcommand is diff or check)
complete -c dircmp -n '__dircmp_subcmd = diff' -F -d 'Directory'
complete -c dircmp -n '__dircmp_subcmd = check' -F -d 'Directory'
