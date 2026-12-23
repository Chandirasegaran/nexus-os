#!/bin/sh
# The same text in any terminal, for side-by-side pictures.
clear
printf '\033[1mNexus Terminal\033[0m  plain, \033[1mbold\033[0m, \033[3mitalic\033[0m, \033[2mdim\033[0m, \033[9mstruck\033[0m, \033[7minverse\033[0m\n'
printf 'Latin    The quick brown fox jumps over the lazy dog. 0123456789 {}[]() -> != <=\n'
printf 'Tamil    தமிழ் வணக்கம், பொறியியல் ஸ்ரீ கௌதம் நன்றி.\n'
printf '         யாதும் ஊரே யாவரும் கேளிர் | end\n'
printf 'Emoji    😀 🚀 ✅ ❤️ 🌿 👨‍👩‍👧 🇮🇳 |\n'
printf 'Wide     日本語テキスト |\n'
printf 'Colours  '
for i in 0 1 2 3 4 5 6 7; do printf '\033[4%sm  \033[0m' $i; done
for i in 0 1 2 3 4 5 6 7; do printf '\033[10%sm  \033[0m' $i; done
printf '\n         '
for i in 1 2 3 4 5 6; do printf '\033[3%sm text%s\033[0m' $i $i; done
printf '\n256      '
i=16; while [ $i -le 51 ]; do printf '\033[48;5;%sm \033[0m' $i; i=$((i+1)); done
printf '\nTrue     '
i=0; while [ $i -lt 64 ]; do printf '\033[48;2;%s;%s;150m \033[0m' $((i*4)) $((255-i*4)); i=$((i+1)); done
printf '\nLines    \033[4munder\033[0m \033[4:2mdouble\033[0m \033[4:3;58:2::220:60:40mcurly\033[0m \033[4:4mdotted\033[0m \033[4:5mdashed\033[0m \033]8;;https://example.org\033\\hyperlink\033]8;;\033\\\n'
printf 'Boxes    ┌──────┬──────┐  ╔════╗  ╭────╮  ▁▂▃▄▅▆▇█ ░▒▓\n'
printf '         │ cell │ cell │  ║ ok ║  │ ok │\n'
printf '         └──────┴──────┘  ╚════╝  ╰────╯\n'
printf 'URL      https://example.org/docs and /etc/hostname\n'
