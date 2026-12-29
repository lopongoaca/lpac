# Generado por elepe console. zsh lo lee en lugar de tu .zshenv: devuelve todo a
# su sitio, carga el tuyo y luego anota qué comando corre en esta consola.
if [[ -n "${ELEPE_ZDOTDIR+x}" ]]; then
  export ZDOTDIR="$ELEPE_ZDOTDIR"
  unset ELEPE_ZDOTDIR
else
  unset ZDOTDIR
fi
if [[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
  source "${ZDOTDIR:-$HOME}/.zshenv"
fi

if [[ -o interactive && -n "$ELEPE_RUN" ]]; then
  typeset -g _elepe_run="$ELEPE_RUN" _elepe_line="$ELEPE_LINE" _elepe_go="$ELEPE_GO"

  # Se anota lo escrito y, aparte, su versión con los alias resueltos.
  # Los comandos que empiezan con espacio son privados: no se anotan.
  _elepe_preexec() { [[ "$1" == ' '* ]] || print -rNn -- "$1" "$3" >| "$_elepe_run" }
  _elepe_precmd() {
    if [[ -n "$_elepe_line" ]]; then
      autoload -Uz add-zle-hook-widget
      add-zle-hook-widget line-init _elepe_restore
    else
      print -n >| "$_elepe_run"
    fi
  }
  # Primer prompt: deja escrito el comando que estaba corriendo, o lo lanza.
  _elepe_restore() {
    add-zle-hook-widget -d line-init _elepe_restore
    BUFFER="$_elepe_line"
    CURSOR=${#BUFFER}
    _elepe_line=
    [[ -n "$_elepe_go" ]] && zle .accept-line
    return 0
  }
  typeset -ga preexec_functions precmd_functions
  preexec_functions+=(_elepe_preexec)
  precmd_functions+=(_elepe_precmd)
fi
unset ELEPE_RUN ELEPE_LINE ELEPE_GO
