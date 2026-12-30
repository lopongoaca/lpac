# Generado por lpac. zsh lo lee en lugar de tu .zshenv: devuelve todo a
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
  # `# lo que quiero` y Enter: sugiere comandos. Elegir uno solo lo escribe.
  typeset -g _elepe_ask_prompt='Conviertes un pedido en comandos de zsh para macOS (herramientas BSD, no GNU). Responde SOLO con opciones, de 2 a 4 si hay formas útiles distintas, la mejor primero. Una por línea, con este formato exacto:
comando ## explicación
El comando va completo en una sola línea, listo para ejecutar. La explicación tiene menos de 9 palabras y va en el idioma del pedido. Si el comando borra o sobrescribe algo, la explicación empieza con "Ojo: ". Lo que falte por saber va en MAYÚSCULAS, como ARCHIVO. Sin markdown, numeración ni nada más. Si el pedido no se puede hacer con un comando, responde una sola línea que empiece con "## " y diga por qué.'

  # Enter se toma en el primer prompt, cuando tu .zshrc ya puso sus teclas.
  _elepe_bind_enter() {
    precmd_functions=(${precmd_functions:#_elepe_bind_enter})
    local map bound
    typeset -gA _elepe_enter
    zle -N _elepe_accept
    for map in main vicmd; do
      bound="${$(bindkey -M $map '^M')##* }"
      [[ -z "$bound" || "$bound" == (undefined-key|_elepe_accept) ]] && continue
      _elepe_enter[$map]="$bound"
      bindkey -M $map '^M' _elepe_accept
    done
  }
  _elepe_accept() {
    local ask='[[:space:]]#\#[[:space:]]#[^[:space:]!#]*'
    setopt localoptions extendedglob
    if [[ "$CONTEXT" == start && "$BUFFER" == ${~ask} && "$BUFFER" != *$'\n'* ]]; then
      _elepe_ask
      return 0
    fi
    local map=main
    [[ "$KEYMAP" == vicmd ]] && map=vicmd
    zle "${_elepe_enter[$map]:-accept-line}"
  }

  # Una tecla: up, down, enter, esc, un número o nada. Con `poll` no espera.
  _elepe_key() {
    local k rest=
    REPLY=
    if [[ "$1" == poll ]]; then
      read -t 0 -sk1 k || return
    else
      read -sk1 k || { REPLY=esc; return }
    fi
    if [[ "$k" == $'\e' ]]; then
      while read -t 0.03 -sk1 k; do
        rest+="$k"
        [[ "$rest" == [\[O]*[A-Za-z~] ]] && break
      done
      case "$rest" in
        '') REPLY=esc ;;
        [\[O]*A) REPLY=up ;;
        [\[O]*B) REPLY=down ;;
      esac
      return
    fi
    case "$k" in
      $'\r'|$'\n') REPLY=enter ;;
      $'\C-p') REPLY=up ;;
      $'\C-n'|$'\t') REPLY=down ;;
      $'\C-c'|$'\C-g') REPLY=esc ;;
      [1-9]) REPLY="$k" ;;
    esac
  }

  _elepe_ask() {
    emulate -L zsh
    setopt extendedglob
    zmodload zsh/zselect zsh/system 2>/dev/null || return
    local request="${BUFFER##[[:space:]#]#}" out= chunk= line fd pid=0 found
    local bin="${commands[claude]}"
    local -a names texts marks ready
    marks=("${region_highlight[@]}")
    CURSOR=${#BUFFER}
    if [[ -z "$bin" ]]; then
      zle -M "Para sugerir comandos hace falta Claude Code (claude)."
      return
    fi
    # Queda en el historial, para volver a ella con ↑.
    print -rs -- "$BUFFER"
    # Solo se envían el pedido y cuáles de estos archivos hay.
    names=(.git package.json pnpm-lock.yaml yarn.lock package-lock.json bun.lock Cargo.toml go.mod pyproject.toml requirements.txt composer.json Gemfile Makefile docker-compose.yml)
    names=(${^names}(N))
    {
      exec {fd}< <(cd -q / && exec "$bin" -p --model haiku --tools "" --setting-sources "" --strict-mcp-config \
        --no-session-persistence --disable-slash-commands --system-prompt "$_elepe_ask_prompt" \
        "Pedido: $request"$'\n'"En la carpeta actual hay: ${names:-nada especial}" </dev/null 2>&1)
      pid=${sysparams[procsubstpid]:-0}
      _elepe_note "Buscando comandos…  Esc cancela"
      local -F limit=$(( SECONDS + 40 ))
      while (( SECONDS < limit )); do
        if zselect -t 10 -a ready -r $fd; then
          sysread -i $fd chunk || break
          out+="$chunk"
        fi
        # También se atiende el teclado, para poder cancelar.
        _elepe_key poll
        [[ "$REPLY" == esc ]] && return
      done
    } always {
      # Un ^C también pasa por aquí.
      (( TRY_BLOCK_ERROR = 0 ))
      [[ -n "$fd" ]] && exec {fd}<&-
      (( pid > 1 )) && kill $pid 2>/dev/null
      POSTDISPLAY=
      region_highlight=("${marks[@]}")
    }

    names=()
    for line in "${(@f)out}"; do
      line="${line//[[:cntrl:]]/ }"
      [[ "$line" == *[^[:space:]]*' ## '* ]] || continue
      names+=("${${line%% \#\# *}##[[:space:]]#}")
      texts+=("${line#* \#\# }")
    done
    if (( ! $#names )); then
      line="${${(f)out}[1]//[[:cntrl:]]/ }"
      line="${line##[#[:space:]]#}"
      zle -M "${line:-No hubo respuesta. Inténtalo de nuevo.}"
      return
    fi

    local -i at=1 i
    while true; do
      _elepe_options
      _elepe_key
      case "$REPLY" in
        up) (( at = at > 1 ? at - 1 : $#names )) ;;
        down) (( at = at < $#names ? at + 1 : 1 )) ;;
        [1-9]) (( REPLY <= $#names )) && { at=$REPLY; found=1; break } ;;
        enter) found=1; break ;;
        esc) break ;;
      esac
    done
    POSTDISPLAY=
    region_highlight=("${marks[@]}")
    if [[ -n "$found" ]]; then
      BUFFER="${names[at]}"
      CURSOR=${#BUFFER}
    fi
    zle -R
  }
  _elepe_note() {
    POSTDISPLAY=$'\n'"  $1"
    region_highlight=("${#BUFFER} $(( ${#BUFFER} + ${#POSTDISPLAY} )) fg=8")
    zle -R
  }
  # Dibuja la lista bajo la línea, con los `names`, `texts` y `at` de quien llama.
  _elepe_options() {
    local -i i from room
    local text mark
    POSTDISPLAY=
    region_highlight=()
    for (( i = 1; i <= $#names; i++ )); do
      mark="  "
      (( i == at )) && mark="› "
      POSTDISPLAY+=$'\n'
      (( from = ${#BUFFER} + ${#POSTDISPLAY} ))
      POSTDISPLAY+="$mark$i  ${names[i]}"
      (( i == at )) && region_highlight+=("$from $(( ${#BUFFER} + ${#POSTDISPLAY} )) fg=cyan,bold")
      # La explicación va al lado si cabe; si no, debajo.
      text="${texts[i]}"
      (( from = ${#BUFFER} + ${#POSTDISPLAY} ))
      if (( ${#names[i]} + ${#text} + 9 < COLUMNS )); then
        POSTDISPLAY+="   $text"
      else
        POSTDISPLAY+=$'\n'"     ${text[1,COLUMNS-7]}"
      fi
      mark=fg=8
      [[ "$text" == Ojo* ]] && mark=fg=yellow
      region_highlight+=("$from $(( ${#BUFFER} + ${#POSTDISPLAY} )) $mark")
    done
    (( from = ${#BUFFER} + ${#POSTDISPLAY} ))
    POSTDISPLAY+=$'\n'"  ↑↓ o número · Enter la escribe sin ejecutarla · Esc cancela"
    region_highlight+=("$from $(( ${#BUFFER} + ${#POSTDISPLAY} )) fg=8")
    zle -R
  }

  typeset -ga preexec_functions precmd_functions
  preexec_functions+=(_elepe_preexec)
  precmd_functions+=(_elepe_precmd _elepe_bind_enter)
fi
unset ELEPE_RUN ELEPE_LINE ELEPE_GO
