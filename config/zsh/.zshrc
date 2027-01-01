export ZSH="$HOME/.oh-my-zsh"
export HISTFILE="$ZDOTDIR/.zsh_history"
export ZSH_COMPDUMP="$ZDOTDIR/.zcompdump-${HOST}-${ZSH_VERSION}"

ZSH_THEME="robbyrussell"
ZSH_CUSTOM="$ZDOTDIR/custom"
plugins=(git sudo zoxide fzf history-substring-search zsh-autosuggestions zsh-syntax-highlighting)

FZF_CTRL_T_COMMAND=
FZF_CTRL_R_COMMAND=
FZF_ALT_C_COMMAND=

source $ZSH/oh-my-zsh.sh

_yudae_zsh_plugins="${XDG_STATE_HOME:-$HOME/.local/state}/yudae/plugins.zsh"
[[ -r "$_yudae_zsh_plugins" ]] && source "$_yudae_zsh_plugins"
unset _yudae_zsh_plugins

export BROWSER="helium-browser"
export PATH=$HOME/.opencode/bin:$PATH
