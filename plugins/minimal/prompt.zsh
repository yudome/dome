typeset -g DOME_PROMPT_CHAR='λ' DOME_PROMPT_INSERT='›' DOME_PROMPT_NORMAL='·'
typeset -g DOME_PROMPT_OK=2 DOME_PROMPT_ERR=1 DOME_PROMPT_DIM=244

typeset -g _dome_color=$DOME_PROMPT_OK _dome_keymap=$DOME_PROMPT_INSERT
typeset -g _dome_git='' _dome_jobs=0 _dome_last=0

function _dome_git_scan {
	local -a rows
	rows=("${(@f)$(git status --porcelain=v2 --branch 2>/dev/null)}")
	local row branch='' dirty=0
	for row in "${rows[@]}"; do
		if [[ $row == '# branch.head '* ]]; then branch=${row#\# branch.head }; continue; fi
		[[ $row == '#'* ]] || dirty=1
	done
	_dome_git=''
	[[ -z $branch || $branch == '(detached)' ]] && return
	_dome_git=" %F{$(( dirty ? DOME_PROMPT_ERR : DOME_PROMPT_OK ))}${branch//\%/%%}%f"
}

function _dome_prompt_build {
	local prefix='' bold=''
	[[ -n $SSH_CONNECTION ]] && prefix+="%F{$DOME_PROMPT_DIM}${HOST%%.*}%f "
	[[ -n $VIRTUAL_ENV ]] && prefix+="%F{$DOME_PROMPT_DIM}${VIRTUAL_ENV:t}%f "
	(( _dome_jobs )) && bold='%B'
	PROMPT="${prefix}${bold}%F{$_dome_color}%(!.#.$DOME_PROMPT_CHAR)%f%b %F{$DOME_PROMPT_DIM}${_dome_keymap}%f "
	RPROMPT="%F{$DOME_PROMPT_DIM}%2~%f${_dome_git}"
}

function _dome_keymap_scan {
	if [[ $KEYMAP == vicmd ]]; then
		_dome_keymap=$DOME_PROMPT_NORMAL
	else
		_dome_keymap=$DOME_PROMPT_INSERT
	fi
}

function _dome_precmd {
	local last=$?
	_dome_last=$last
	_dome_color=$(( last ? DOME_PROMPT_ERR : DOME_PROMPT_OK ))
	_dome_jobs=$#jobstates
	_dome_keymap_scan
	_dome_git_scan
	_dome_prompt_build
}

function _dome_info {
	local dim=$'\e[38;5;244m' err=$'\e[31m' reset=$'\e[0m'
	(( _dome_last )) && print -r -- "${err}status $_dome_last${reset}"
	(( _dome_jobs )) && print -r -- "${dim}jobs $_dome_jobs${reset}"
	local -a visible hidden
	visible=(*(N)) hidden=(.*(N))
	print -r -- "${dim}${USER}@${HOST%%.*}:${PWD/#$HOME/~} files ${#visible} (${#hidden})${reset}"
}

function _dome_magic {
	local listing
	listing="$(dirs -v 2>/dev/null)"$'\n'"$(ls -CF --color=always --group-directories-first 2>/dev/null)"
	git rev-parse --is-inside-work-tree >/dev/null 2>&1 && listing+=$'\n'"$(git status -sb 2>/dev/null)"
	print -r -- "$listing" | less -XFR
}

function _dome_accept {
	if [[ -z $BUFFER ]]; then
		_dome_info
		_dome_magic
		zle redisplay
	else
		zle .accept-line
	fi
}

function _dome_keymap_select {
	_dome_keymap_scan
	_dome_prompt_build
	zle reset-prompt
}

precmd_functions=(${precmd_functions:#_dome_precmd} _dome_precmd)

if [[ -o interactive ]]; then
	zle -N accept-line _dome_accept
	zle -N zle-keymap-select _dome_keymap_select
fi
