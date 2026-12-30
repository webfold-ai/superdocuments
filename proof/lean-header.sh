# The release used by the compact runner predates Lean module headers.
# Only adapt its exact preamble. The existing body checks and byte comparison still apply.
lean_module_header() {
    if [[ $(sed -n '3p' "$1") == 'import Aeneas' &&
          $(sed -n '4p' "$1") == 'open Aeneas Aeneas.Std Result ControlFlow Error' ]]; then
        sed -i '3c\module\npublic import Aeneas\n@[expose] public section' "$1"
    fi
}
