#!/bin/sh
# Compila e instala o applet para quem usa (padrão) ou sob outro prefixo:
#   ./install.sh                 -> ~/.local
#   ./install.sh /usr/local      -> o sistema inteiro (rode como root)
#   ./install.sh --remover [pfx] -> tira o binário e o .desktop
# O binário entra antes do .desktop e sai depois dele: um .desktop sem binário
# deixa um buraco na topbar.
set -e
id=io.github.meowsystem.Performance
bin=meowsystem-performance
cd "$(dirname "$0")"

if [ "${1:-}" = "--remover" ]; then
  prefix="${2:-$HOME/.local}"
  rm -f "$prefix/share/applications/$id.desktop"
  for arte in desempenho equilibrado economia gpu grafico reiniciar ventoinha; do
    rm -f "$prefix/share/icons/hicolor/scalable/status/performance-$arte-symbolic.svg"
  done
  rm -f "$prefix/bin/$bin"
  echo "Removido de $prefix."
  exit 0
fi

prefix="${1:-$HOME/.local}"
cargo build --release --locked
alvo="${CARGO_TARGET_DIR:-target}"
install -Dm0755 "$alvo/release/$bin" "$prefix/bin/$bin"
for arte in desempenho equilibrado economia gpu grafico reiniciar ventoinha; do
  install -Dm0644 "data/icones/performance-$arte-symbolic.svg" "$prefix/share/icons/hicolor/scalable/status/performance-$arte-symbolic.svg"
done
mkdir -p "$prefix/share/applications"
sed "s|@bindir@|$prefix/bin|" "data/$id.desktop.in" > "$prefix/share/applications/$id.desktop"
echo "Instalado. Acrescente \"Modo performance\" em Configurações > Área de trabalho > Painel > Applets."
