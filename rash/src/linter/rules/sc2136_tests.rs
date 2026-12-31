use super::*;

const BASIC_FLAGGED: &[&str] = &[
    "if [ -f file ]; do echo \"exists\"; done",
    "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; do\n    echo \"2\"\nfi",
    "if [ -f outer ]; then\n    if [ -f inner ]; do\n        echo \"nested\"\n    fi\nfi",
];

const BASIC_CLEAN: &[&str] = &[
    "if [ -f file ]; then echo \"exists\"; fi",
    "while [ -f file ]; do echo \"exists\"; done",
    "for i in 1 2 3; do echo $i; done",
    "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; then\n    echo \"2\"\nfi",
    "# if [ -f file ]; do echo \"test\"",
    "case $var in\n    pattern) do_something ;;\nesac",
];

const ISSUE_1515_CLEAN: &[&str] = &[
    "#!/bin/bash\nn=1\nif [ \"${n}\" -gt 0 ]; then for l in a b; do echo \"${l}\"; done; fi\n",
    "if [ \"$n\" -gt 0 ]; then while read -r l; do echo \"$l\"; done; fi",
    "if true; then until false; do break; done; fi",
    "if true; then select opt in a b; do echo \"$opt\"; break; done; fi",
    "if false; then echo no; elif [ \"$n\" -gt 0 ]; then for l in a b; do echo \"$l\"; done; fi",
];

const ISSUE_1515_FLAGGED: &[&str] = &[
    "if [ \"$x\" = 1 ]; do echo hi; fi",
    "if true; do echo hi; done",
    "if [ \"$x\" -gt 0 ]; do for i in a b; do echo \"$i\"; done; fi",
];

const NESTED_CLEAN: &[&str] = &[
    "if while for x in a; do echo \"$x\"; done; do true; done; then echo ok; fi",
    "while if true; then true; fi; do echo ok; done",
    "if cat <<EOF; then\nif true; do echo x\nEOF\nfi",
];

const NESTED_FLAGGED: &[&str] = &[
    "if if true; then true; fi; do echo bad; fi",
    "if if true; then false; else true; fi; do echo bad; fi",
    "if false; then echo 1; elif if true; then true; fi; do echo bad; fi",
    "echo \"$(if true; do echo bad; fi)\"",
];

const BRACES_CASE_REDIR_CLEAN: &[&str] = &[
    "if [[ ${do} == 1 ]]; then echo ok; fi",
    "echo ${if} ${do}",
    "if grep -q {do} file; then echo ok; fi",
    "case \"$x\" in if) echo 2;; do) echo 3;; esac",
    "case \"$x\" in (if) echo 2;; (do) echo 3;; esac",
    "if case \"$x\" in a|do) true;; esac; then echo ok; fi",
    "case \"$x\" in\n  if|do)\n    echo kw\n    ;;\nesac",
    "case \"$x\" in\n  a|esac)\n    echo kw\n    ;;\nesac",
    "if cmd >| do; then echo ok; fi",
    "if cmd >&do; then echo ok; fi",
    "if cmd <&do; then echo ok; fi",
    "if cmd &>do; then echo ok; fi",
    "if time -p for x in a b; do echo \"$x\"; done; then echo ok; fi",
];

const BRACES_CASE_REDIR_FLAGGED: &[&str] = &[
    "if [ ${#arr[@]} -gt 0 ]; do echo bad; fi",
    "{ if true; do echo bad; fi; }",
    "foo() { if true; do echo bad; fi; }",
    "case \"$x\" in a) if true; do echo bad; fi;; esac",
    "if cmd >| out; do echo bad; fi",
    "if true; do>&2 echo bad; fi",
    "time -p if true; do echo bad; fi",
];

const BRACKET_ARITH_CLEAN: &[&str] = &[
    "if [[ $x =~ (do|done) ]]; then echo ok; fi",
    "if [[ $x =~ (]]|do) ]]; then echo ok; fi",
    "if [[ $x == @(a|do) ]]; then echo ok; fi",
    "if [[ $x == @(]]|do) ]]; then echo ok; fi",
    "if [[ $x == a || do == $x ]]; then echo ok; fi",
    "if [[ $a == 1 ]]>/dev/null; then while [[ $b == 1 ]]; do echo ok; done; fi",
    "for (( if = 0; if < 1; if++ )); do echo $if; done",
    "if (( do > 0 )); then echo ok; fi",
    "if ((\n    do > 0\n)); then echo ok; fi",
    "for ((\n    if = 0; if < 1; if++\n)); do echo \"$if\"; done",
    "for (( ; if < 10; if++ )); do echo \"$if\"; done",
    "if (((a) && do)); then echo ok; fi",
    "if (( (a) && do )); then echo ok; fi",
    "if (( a && do )); then echo ok; fi",
    "if (( ((a + b) * c) && do )); then echo ok; fi",
    "for (( ((i = 0)); if < 10; if++ )); do echo \"$if\"; done",
    "for (( ; ((if < 10)); if++ )); do echo \"$if\"; done",
    "x=$(( (( if = 0 && do )); true ); echo x)",
    "if (( \\\n    do > 0\n)); then echo ok; fi",
    "for (( \\\n    if = 0; if < 1; if++\n)); do echo \"$if\"; done",
    "if (( \"${x:-\")\"}\" && do )); then echo ok; fi",
    "if (( \"$(echo \")\")\" && do )); then echo ok; fi",
    "if (( ${x#)} && do )); then echo ok; fi",
    "cat <<EOF\ndon't forget\nEOF\nif (( do > 0 )); then echo ok; fi",
    "cat <<'EOF'\ndon't forget\nEOF\nif (( do > 0 )); then echo ok; fi",
    "x=\"${x//'/}\"\nif (( do > 0 )); then echo ok; fi",
    "msg=\"${err:-can't open}\"\nif (( do > 0 )); then echo ok; fi",
    "if (( \"${x:-'}\" && do )); then echo ok; fi",
    "if (( \"${x:-$'}\" && do )); then echo ok; fi",
    "if (( $(case $x in a) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case \"$x\" in a|esac) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case \"$x\" in @(a|b)) echo 1;; esac) && do )); then echo ok; fi",
    "x=\"$(case $x in a) echo '\"';; esac)\"\nif (( do > 0 )); then echo ok; fi",
    "case $x in\n  a)\n    if (( do > 0 )); then echo ok; fi\n    ;;\nesac",
    "echo `if (( do > 0 )); then echo ok; fi`",
    "if (( \\\r\n    do > 0\r\n)); then echo ok; fi",
    "grep --ignore-case foo bar\nfor x in a b; do echo \"$x\"; done\nif (( do > 0 )); then echo ok; fi",
    "case=1\nfor x in a b; do\n  if (( do > 0 )); then echo ok; fi\ndone",
    "json=${json#{}\nif (( do > 0 )); then echo ok; fi",
    "if (( $(if (( do > 0 )); then echo ok; fi) > 0 )); then echo ok; fi",
    "# (unclosed ${x\n# case in\nif (( do > 0 )); then echo ok; fi",
    "echo \"é\"; if (( do > 0 )); then echo ok; fi",
    "if (( a=${x#)} && do )); then echo ok; fi",
    "if (( $(echo a\\)) && do )); then echo ok; fi",
    "if (( case > 0 )); then echo ok; fi\nif (( in > 0 && do > 0 )); then echo ok; fi",
    "$GREP case file\nfor x in a b; do echo \"$x\"; done\nif (( do > 0 )); then echo ok; fi",
    "${GREP} case in\nif (( do > 0 )); then echo ok; fi",
    "echo $(true) case in\nif (( do > 0 )); then echo ok; fi",
    "if (( $(case $x in a) $cmd esac ;; b) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in a) echo 1;; esac>/dev/null) && do )); then echo ok; fi",
    "if (( $(case $x in $p@(a|b)) echo 1;; esac) && do )); then echo ok; fi",
    "case$x foo in\nif (( do > 0 )); then echo ok; fi",
    "if (( $(case $x in esac$y) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in a) esac$y ;; esac) && do )); then echo ok; fi",
    "if (( a<(if && do) )); then echo ok; fi",
    "if (( 1<<(if && do) )); then echo ok; fi",
    "if (( $(case in in (a) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case \"\" in (a) echo 1;; esac) && do )); then echo ok; fi",
    "x=`echo 1`#; if (( do > 0 )); then echo ok; fi",
    "if (( `echo 10`#5 && do )); then echo ok; fi",
    "if (( $(echo 10)#5 && do )); then echo ok; fi",
    "echo `#`; if (( do > 0 )); then echo ok; fi",
    "if (( `echo 1 # hi` && do )); then echo ok; fi",
    "echo `echo case x in; if (( do > 0 )); then echo ok; fi`",
    "> case\necho in\nif (( do > 0 )); then echo ok; fi",
    "< case echo in\nif (( do > 0 )); then echo ok; fi",
    "if (( $(time -p case $x in a) echo 1;; esac) && do )); then echo ok; fi",
    "for (( case = 0; in < 10; if = 1 )); do echo ok; done",
    "if (( case > 0 && x && in > 0 && do )); then echo ok; fi",
    "if (( case + in && do )); then echo ok; fi",
    "if (( case == in && do )); then echo ok; fi",
    "for (( case = in; if < 10; if++ )); do echo \"$if\"; done",
    "if (( $(x=$(( case = in )); echo 1) && do )); then echo ok; fi",
    "if (( (case + in) && do )); then echo ok; fi",
    "if [[ $x == 1 && case == in ]]; then echo ok; fi\nif (( do > 0 )); then echo ok; fi",
    "if [[ -z $x || case != in ]]; then echo ok; fi\nif (( do > 0 )); then echo ok; fi",
    "if [[ $(case $x in a) echo 1;; esac) == 1 && case == in ]]; then echo ok; fi\nif (( do > 0 )); then echo ok; fi",
    "if (( $(foo() { case $x in a) echo 1;; esac; }; foo) && do )); then echo ok; fi",
    "if (( $(function foo { case $x in a) echo 1;; esac; }; foo) && do )); then echo ok; fi",
    "if (( $(coproc bg { case $x in a) echo 1;; esac; }) && do )); then echo ok; fi",
    "if [[ ( case == in ) && case == in ]]; then echo ok; fi\nif (( do > 0 )); then echo ok; fi",
    "if [[ $(if [[ $a == 1 && case == in ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi) == 1 ]]; then echo ok; fi",
    "if (( a<(case + in) && do )); then echo ok; fi",
    "if (( 1<<(case + in) && do )); then echo ok; fi",
    "if (( $(coproc case $x in a) echo 1;; esac; wait) && do )); then echo ok; fi",
    "if (( $(case \"$x\" in [\\)] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case \"$x\" in [) echo a[0];; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [) [ -n \"$x\" ] && echo 1;; esac) && do )); then echo ok; fi",
    "declare -a a=() case x in\nif (( do > 0 )); then echo ok; fi",
    "declare a=() case x in\nif (( do > 0 )); then echo ok; fi",
    "if (( $(if [[ $x =~ [(] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ [)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ [[:alpha:]()]+ ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(case\\\n $x in a) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case \"a b\" in a) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ [\\\\] ]]; then case $x in a) echo 1;; esac; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a|[)]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~\n[)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ $(echo a)[)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ ($x == 1)]]; then case $x in a) echo 1;; esac; fi) && do )); then echo ok; fi",
    "if (( $( (echo 1)# ; case x in\necho 2) && do )); then echo ok; fi",
    "echo hi >| case foo in\nif (( do > 0 )); then echo ok; fi",
    "if (( $(echo hi >| [[; case $x in a) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(if [[ (( -r <(case $x in a) echo 1;; esac) )) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "case\\\nx foo in\nif (( do > 0 )); then echo ok; fi",
    "coproc FOO=1 case x in\nif (( do > 0 )); then echo ok; fi",
    "x=$(( if && do ))",
    "if (( $(( if && do )) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ^[)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ^[(] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ a[)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a|#) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ ($x =~ a)]]; then case $x in a) echo 1;; esac; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a;b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a&&b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a||b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ (a#b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if [[ $x =~ [ ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if [[ $x =~ [[: ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if (( $(if [[ $x =~ [$(if [ -f / ]; then echo a; fi)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ \\\n    (a b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ <(echo a) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([$]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([${a}]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([$(echo a)]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([`echo a`]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([^$]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ [$(echo a)](a b) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([\\\n] a]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([\\\n^] a]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ ([^\\\n] a]) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ \n# (\nfoo ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ \n#(\nfoo ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x == @(a|#) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if [[ $x == @(#) ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if [[ $x == @(a #) ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if [[ $x == @(<(a)) ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if (( $(if [[ $x == !(#) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x == [!]] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x != *(a|#) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if [[ ($x == @(a)) ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if (( $(if [[ $x == <(echo a) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if [[ $x == @([) ]]; then echo 1; fi; if (( do > 0 )); then echo ok; fi",
    "if (( $(if [[ $x == @([) ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if [[ $x =~ a|]]|do ]]; then echo ok; fi",
    "if [[ $x =~ a|]] && do == 1 ]]; then echo ok; fi",
    "( if [[ $x =~ [)] || do == 1 ]]; then echo ok; fi )",
    "if [[ $x =~ \"a\n\"[)] ]]; then echo ok; fi",
    "case \"a\nb\" in *) echo ok;; esac",
    "x='a\nb'\ncat <<EOF\n[[\nEOF\nif (( do > 0 )); then echo ok; fi",
    "if cmd <(if true; then cat <(for x in a; do echo \"$x\"; done); fi); then echo ok; fi",
    "if (( $( (case $x in a) echo 1;; esac); echo 1) && do )); then echo ok; fi",
    "if [ $(( do + 1 )) -gt 0 ]; then echo ok; fi",
    "if (( $(if [[ $x == @(#) ]]; then echo \"1)\"; fi | wc -c) && do )); then echo ok; fi",
    "if (( \"$(case $a in foo) echo 1;; esac)\" && do )); then echo ok; fi",
    "x=\"${a:-${b:-can't}}\"\nif (( do > 0 )); then echo ok; fi\ny=\"${a:-${b:-won't}}\"",
    "x=\"`echo \\\"a'b\\\"`\"\nif (( do > 0 )); then echo ok; fi\ny=\"`echo \\\"c'd\\\"`\"",
    "x=`echo 1 # \\\ncomment`\ncat <<EOF\n'\nEOF\nif (( do > 0 )); then echo ok; fi",
    "((case $x in a) echo 1;; esac); echo 1)\nif (( do > 0 )); then echo ok; fi",
    "x=$( ((case $x in a) echo 1;; esac); echo 1) )\nif (( do > 0 )); then echo ok; fi",
    "x=$'unclosed\nif (( do > 0 )); then echo ok; fi",
    "if (( if\n&& do )); then echo ok; fi",
    "if (( $(if [[ $x == [)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "case $x in [(]) echo 1;; esac\nif (( do > 0 )); then echo ok; fi",
    "if (( $( ((echo 1; case $x in a) echo 2;; esac); echo 3) ) && do )); then echo ok; fi",
    "case $x in *[(]) echo 1;; esac\nif (( do > 0 )); then echo ok; fi",
    "if (( $(case $x in [a]#) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in @(#)) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in @(a|#)) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(if [[ $x == [\"a b\")] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $( ((echo case foo in); echo 1) ) && do )); then echo ok; fi",
    "if (( $( ((echo 1; if [[ $x =~ [)] ]]; then echo 2; fi); echo 3) ) && do )); then echo ok; fi",
    "if (( if \\\n && do )); then echo ok; fi",
    "if (( $(>/dev/null case foo in) && do )); then echo ok; fi",
    "if (( $(case $x in [)a[0]=1;; esac) && do )); then echo ok; fi",
    "if [[ $x == [$'\\''] ]]; then echo ok; fi\nif (( $(case $x in [)] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [${a:-]}) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [`echo a b`)] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [${a:-a b})] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$'\\' ')] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [\"$(echo \" \")\")] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$(case $y in a) echo \" \";; esac))] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(if [[ $x == [[:a)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x == [[:[)] ]]; then echo 1; fi) && do )); then echo ok; fi",
    "if (( $((echo 1; if [[ $a =~ [)] ]]; then echo 2; fi); echo 3) && do )); then echo ok; fi",
    "if (( $( ((echo 1; foo() case $x in a) echo 2;; esac; foo); echo 3) ) && do )); then echo ok; fi",
    "if (( $( ((echo 1; time -p case $x in a) echo 2;; esac); echo 3) ) && do )); then echo ok; fi",
    "x=\"`if (( $(if [[ $x =~ [\\\"a]\\\")] ]]; then echo 1; fi) && do )); then echo ok; fi`\"",
    "if (( $(if [[ $x == [$(if [[ $y == !([)]) ]]; then echo 1; fi) ]]; then echo 2; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x == [$(if [[ $y == [[:a)] ]]; then echo 1; fi) ]]; then echo 2; fi) && do )); then echo ok; fi",
    "if (( $(case $x in [$(case $y in [)] ) echo 1;; esac) ) echo 2;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$(case $y in @(a)) echo \" \";; esac))] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$(case $y in a*(b)) echo \" \";; esac))] ) echo 1;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$(echo case foo in)] ) echo 1;; esac) && do )); then echo ok; fi",
    "if ((cat <(for x in 1; do echo 1; done) ); true); then echo ok; fi",
    "if (( $( ((echo 1; >if case foo in); echo 3) ) && do )); then echo ok; fi",
    "if (( $(case $x in [\\\n]) echo 1;; esac) && do )); then echo ok; fi",
    r#"x="`echo '\`' ; echo '\`' ; if (( 1 && do )); then echo ok; fi`""#,
    "if (( $(case $x in [$(case $y in [)] ) echo 1;; esac))] ) echo 2;; esac) && do )); then echo ok; fi",
    "if (( $(case $x in [$(>f case foo in))] ) echo 1;; esac) && do )); then echo ok; fi",
    "x=\"`if (( $(if [[ ($x == [\\\n])a]) ]]; then echo 1; fi) && do )); then echo ok; fi`\"",
    r#"if (( $(case $x in [[:a'b:]]') echo '1';; esac) && do )); then echo ok; fi"#,
    r#"if (( $(case '[a' in [$(if [[ ")" =~ [)] ]]; then echo a; fi)) echo 1;; esac) && do )); then echo ok; fi"#,
    r#"if (( $(case '[' in [$(foo() case $y in a)a[0]=1;; esac)) echo 1;; esac) && do )); then echo ok; fi"#,
    r#"if (( $(case '[' in [$(>if case foo in))a[0]=1;; esac) && do )); then echo ok; fi"#,
    "if (( x <(case + in) && do )); then echo ok; fi",
    "if (( x >(case + in) && do )); then echo ok; fi",
    "if (( $(if [[ ($x =~ [a) ]]; then echo 0; else echo 1; fi) && do )); then echo ok; fi",
    "op=+; if (( if $op do )); then echo ok; fi",
    "op=+; if (( (case $op in) && do )); then echo ok; fi",
    "if [[ $(( if && do )) == 1 ]]; then echo ok; fi",
    "if (( $(if [[ ($s =~ [)a]) ]]; then echo 1; else echo 0; fi) && do )); then echo ok; fi",
    r#"if (( $(if [[ "(" =~ [)(] ]]; then echo 0; else echo 1; fi) && do )); then echo ok; fi"#,
    "if (( 1 + $(if [[ $x =~ [a([x )]) ]]; then echo 1; else echo 0; fi) && do )); then echo ok; fi",
    "if (( $(if [[ ($x =~ ['\n'$(cat <<EOF\n)\nEOF\n))]) ]]; then echo 1; else echo 0; fi) && do )); then echo ok; fi",
    "if (( $(case foo in [a)]:;; esac) && do )); then echo ok; fi",
    "op=+; if (( (case $op in + 1) && do )); then echo ok; fi",
    "op=+; if (( (case $op in && 1) && do )); then echo ok; fi",
    "op=+; if (( case $op in && do )); then echo ok; fi",
];

const BRACKET_ARITH_FLAGGED: &[&str] = &[
    "if (( ${x:-\")\"} )); do echo bad; fi",
    "if (( x > 0 )); do echo bad; fi",
    "if (( $(if true; do echo bad; fi) > 0 )); then echo ok; fi",
    "if (( `if true; do echo bad; fi` > 0 )); then echo ok; fi",
    "if (( 1+$(if true; do echo bad; fi) )); then echo ok; fi",
    "if (($(case $x in esac$y) if true; do echo bad; fi;; esac))); then echo ok; fi",
    "if (($(foo() { case $x in a) if true; do echo bad; fi;; esac; }))); then echo ok; fi",
    "if (( $(if [[ $x =~ [)] ]]; then if true; do echo bad; fi; fi))); then echo ok; fi",
    "if (( $(if [[ $x =~ [\\\\] ]]; then case $x in a) if true; do echo bad; fi;; esac; fi))); then echo ok; fi",
    "if (( $(if [[ $x =~ (a|[)]) ]]; then if true; do echo bad; fi; fi))); then echo ok; fi",
    "if [[ (( -r <(if true; do echo bad; fi) )) ]]; then echo ok; fi",
    "if (( $(if [[ $x =~ a[)] ]]; then if true; do echo bad; fi; fi))); then echo ok; fi",
    "if (( $(if [[ $x =~ ([$(echo a)]) ]]; then if true; do echo bad; fi; fi) && do )); then echo ok; fi",
    "if (( $(if [[ $x =~ \n# )\nfoo ]]; then if true; do echo bad; fi; fi))); then echo ok; fi",
    "if [[ $x =~ [(] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $x == <(if true; do echo bad; fi) ]]; then echo ok; fi",
    "if [[ $x =~ \"a\n\"[(] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $x == \"a\n\"@(a|#) ]]; then echo ok; fi\nif true; do echo bad; fi",
    "echo \"a\n$(if true;\ndo echo bad; fi)\nb\"",
    "( [[ $x == 1 )\nif true; do echo bad; fi",
    "if cmd <(if true; then cat <(for x in a; do echo \"$x\"; done); fi); do echo bad; fi",
    "cat <((if true; do echo bad; fi))",
    "if ( (( a > 0 )); if true; do echo bad; fi ); then echo ok; fi",
    "((echo hi); if true; do echo bad; fi)",
    "((( a > 0 )); if true; do echo bad; fi )",
    "((echo \"${x:-\"))\"}\"); if true; do echo bad; fi)",
    "((echo \"$(printf \"))\")\"); if true; do echo bad; fi)",
    "((echo ${x:-))}); if true; do echo bad; fi)",
    "((echo $(case $x in a) echo 1;; esac)); if true; do echo bad; fi)",
    "if [[ $x == 1 ]]>/dev/null; do echo bad; fi",
    "if [[ $x == 1 ]]; do echo bad; fi",
    "if [[ $x == @(#) ]]; then echo \"; [[ \"; fi\nif true; do echo bad; fi",
    "echo $(echo 10)#5; echo \"; [[ \"\nif true; do echo bad; fi",
    "x=`echo 1`#; echo \"; [[ \"\nif true; do echo bad; fi",
    "echo \"$(case $a in foo) echo \"; [[ \";; esac)\"\nif true; do echo bad; fi",
    "((case $x in a) echo 1;; esac); if true; do echo bad; fi)",
    "if [[ $x =~ (a\nb) ]]; then echo ok; fi\ncat <<EOF\n[[\nEOF\nif true; do echo bad; fi",
    "if [[ $x == [(] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if (($(case $x in [)] ) if true; do echo bad; fi;; esac))); then echo ok; fi",
    "x=\"`echo \\\"a\\\\\\\"'b\\\"`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "if [[ $x =~ [']'] ]]; then echo ok; fi\necho \"; [[ \"\nif true; do echo bad; fi",
    "if [[ $x =~ [\"a \"] ]]; then echo ok; fi\necho \"; [[ \"\nif true; do echo bad; fi",
    "if (( $( ((echo 1; case $x in a) echo 2;; b) echo 3;; esac); if true; do echo bad; fi)) > 0 )); then echo ok; fi",
    "if (($(case $x in a[)] ) if true; do echo bad; fi;; esac))); then echo ok; fi",
    "if [[ $x == [[:alpha:] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $x == [\\a] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $x == [^\\]] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "((echo 1; if [[ $x =~ [(] ]]; then echo 2; fi); if true; do echo bad; fi)",
    "x=\"`echo \\\"a\\\\\\\\\\\"`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`echo \\\"${a#\\\\\\\"}\\\"`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`if [[ $x =~ \\\"(\\\" ]]; then echo 1; fi`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "if [[ !(-n a)]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ ($x == [)&&a] ]]; then echo 1; fi\nif true; do echo bad; fi",
    "if [[ $x =~ ([[:a]) ]]; then echo ok; fi\nif true; do echo bad; fi",
    ">/dev/null [[ a\nif true; do echo bad; fi",
    "x=\"`echo \\\\\"hi`\"; echo \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`echo \"a\\\"`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`echo \\\"a\" ; echo '$('`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`\\\\a[[ ; if true; do echo bad; fi`\"",
    "x=\"`if [[ -n \\\\a# ]]; then echo 1; fi; if true; do echo bad; fi`\"",
    "x=\"`echo $'a\\\\' ; [[ '`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "x=\"`echo $'a\\\\\\'' ; echo '; [[ '`\"\necho \"; [[ \"\nif true; do echo bad; fi",
    "if [[ ($x == [\\\n]) ]]; then echo ok; fi\nif true; do echo bad; fi",
    "x=\"`echo \\\"a\\\\\\\n\\\" ; [[ a\\\" ; if true; do echo bad; fi`\"",
    "if ((cat <(if true; do echo bad; fi) ); true); then echo ok; fi",
    concat!(
        r#"x="`echo '\`'`"; echo "; [[ ""#,
        "\nif true; do echo bad; fi"
    ),
    concat!(
        r#"x="`echo $'a\\\`'`"; echo "; [[ ""#,
        "\nif true; do echo bad; fi"
    ),
    concat!(
        r#"x=`echo $'a\\' ; [[ '`"#,
        "\necho \"; [[ \"\nif true; do echo bad; fi"
    ),
    concat!(
        r#"x=`echo "a\\" ; [[ "`"#,
        "\necho \"; [[ \"\nif true; do echo bad; fi"
    ),
    concat!(r#"x=`echo \\"`; echo "; [[ ""#, "\nif true; do echo bad; fi"),
    r#"x=`echo "a\\\" ; echo "; [[ "; if true; do echo bad; fi`"#,
    "x=\"`if [[ a == a ]]\\\n; then echo 1; fi; if true; do echo bad; fi`\"",
    concat!(
        r#"if [[ $x == [[:a'b:]]' ]]; then echo '1'; fi"#,
        "\nif true; do echo bad; fi"
    ),
    concat!(
        r#"if [[ ($x == [$(if [[ ")" =~ [)] ]]; then echo a; fi)) ]]; then echo ok; fi"#,
        "\nif true; do echo bad; fi"
    ),
    concat!(
        r#"if [[ ($x == [$(foo() case $y in a)a[0]=1;; esac)) ]]; then echo ok; fi"#,
        "\nif true; do echo bad; fi"
    ),
    "if [[ ($x =~ [a) ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $s =~ [)(] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $s =~ [a)b(c] ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $x =~ [a([x (]) ]]; then echo ok; fi\nif true; do echo bad; fi",
    "if [[ $(case foo in [a)]:;; esac) == \"\" ]]; then echo ok; fi\nif true; do echo bad; fi",
    "op=+; if [[ $(( case $op in && 1 )) == 0 ]]; then echo ok; fi\nif true; do echo bad; fi",
];

const QUOTES_SUBS_CLEAN: &[&str] = &[
    "if [ \"${x:-\"a; do\"}\" = y ]; then echo ok; fi",
    "if [ \"$(case $x in a) echo \"hi; do\";; esac)\" = x ]; then echo ok; fi",
    "if [ \"$(echo \"a; do something\")\" = x ]; then echo ok; fi",
    "if [ `for x in a; do echo $x; done` = a ]; then echo ok; fi",
    "if [ \"$x\" = $'it\\'s; do ' ]; then echo ok; fi",
    "if echo \"a; do\"; then echo ok; fi",
    "if grep -q do file; then echo ok; fi",
];

const QUOTES_SUBS_FLAGGED: &[&str] = &[
    "if [ \"${x:-\"a # b\"}\" = bar ]; do echo bad; fi",
    "if [ \"$(echo \"a # b\")\" = x ]; do echo bad; fi",
    "if [ \"$x\" = $'it\\'s' ]; do echo bad; fi",
];

fn assert_clean(cases: &[&str]) {
    for code in cases {
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "unexpected SC2136 diagnostic for `{code}`: {:?}",
            result.diagnostics
        );
    }
}

fn assert_flagged(cases: &[&str]) {
    for code in cases {
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "expected 1 SC2136 diagnostic for `{code}`, got {:?}",
            result.diagnostics
        );
        assert_eq!(result.diagnostics[0].code, "SC2136");
        assert!(result.diagnostics[0].message.contains("'then'"));
    }
}

#[test]
fn test_sc2136_basic_if_elif_and_loops() {
    assert_flagged(BASIC_FLAGGED);
    assert_clean(BASIC_CLEAN);
    let multi = "if [ -f file1 ]; do echo \"1\"; fi\nif [ -f file2 ]; do echo \"2\"; fi\n";
    assert_eq!(check(multi).diagnostics.len(), 2);
}

#[test]
fn test_sc2136_issue_1515_loops_after_if_and_elif_then() {
    assert_clean(ISSUE_1515_CLEAN);
    assert_flagged(ISSUE_1515_FLAGGED);
}

#[test]
fn test_sc2136_nested_conditions_and_two_phase_clauses() {
    assert_clean(NESTED_CLEAN);
    assert_flagged(NESTED_FLAGGED);
}

#[test]
fn test_sc2136_braces_case_and_redirections() {
    assert_clean(BRACES_CASE_REDIR_CLEAN);
    assert_flagged(BRACES_CASE_REDIR_FLAGGED);
}

#[test]
fn test_sc2136_double_bracket_and_arithmetic() {
    assert_clean(BRACKET_ARITH_CLEAN);
    assert_flagged(BRACKET_ARITH_FLAGGED);
}

#[test]
fn test_sc2136_nested_quotes_substitutions_and_depth() {
    assert_clean(QUOTES_SUBS_CLEAN);
    assert_flagged(QUOTES_SUBS_FLAGGED);
    let deep = format!(
        "if [ {}x{} = x ]; then echo ok; fi",
        "\"$(".repeat(200),
        ")\"".repeat(200)
    );
    assert_eq!(check(&deep).diagnostics.len(), 0);

    let unclosed = format!("{}x", "(".repeat(2000));
    assert_eq!(check(&unclosed).diagnostics.len(), 0);

    let seq = format!(
        "{}if (( do > 0 )); then echo ok; fi",
        "(( i++ ))\n".repeat(2000)
    );
    assert_eq!(check(&seq).diagnostics.len(), 0);

    let proc_scale = "cat <(echo 1)\n".repeat(2000);
    assert_eq!(check(&proc_scale).diagnostics.len(), 0);

    let bracket_scale = format!(
        "if [[ $x == {} ]]; then echo ok; fi\ncase $x in \"\"{}) echo 1;; esac\n",
        "[".repeat(4000),
        "[".repeat(4000),
    );
    assert_eq!(check(&bracket_scale).diagnostics.len(), 0);

    let ansi_bracket_scale = format!(
        "if [[ $x == {}$'\\']' ]]; then echo ok; fi\n",
        "[$'\\'']".repeat(5000),
    );
    assert_eq!(check(&ansi_bracket_scale).diagnostics.len(), 0);

    let unclosed_bracket_scale = format!("x='unclosed\n{}", "[\"]".repeat(5000));
    assert_eq!(check(&unclosed_bracket_scale).diagnostics.len(), 0);

    let arith_db_scale = format!("$(({}{}", "(".repeat(2000), "[[;".repeat(2000));
    assert_eq!(check(&arith_db_scale).diagnostics.len(), 0);

    let nested_cmdsub_bracket = format!(
        "{}a{}",
        "[$(if [[ $x == ".repeat(500),
        " ]]; then :; fi)]".repeat(500),
    );
    assert_eq!(check(&nested_cmdsub_bracket).diagnostics.len(), 0);

    let t0 = std::time::Instant::now();
    let deep_regex_cmdsub = "[[ x =~ ([$(".repeat(40_000);
    assert_eq!(check(&deep_regex_cmdsub).diagnostics.len(), 0);
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(1),
        "deep_regex_cmdsub took {:?}",
        t0.elapsed()
    );
}

#[test]
fn test_sc2136_spans_messages_utf8_and_eof() {
    let single = check("if true; do echo hi; fi");
    assert_eq!(single.diagnostics.len(), 1);
    assert_eq!(single.diagnostics[0].span, Span::new(1, 1, 1, 12));
    assert!(single.diagnostics[0].message.contains("'if'"));

    let multi_elif = check("if false; then\n  echo 1\nelif true\ndo\n  echo 2\nfi");
    assert_eq!(multi_elif.diagnostics.len(), 1);
    assert_eq!(multi_elif.diagnostics[0].span, Span::new(3, 1, 4, 3));
    assert!(multi_elif.diagnostics[0].message.contains("'elif'"));

    // Non-ASCII UTF-8 prefix (`é` = 2 bytes; `echo "é"; ` = 11 bytes -> `if` at byte col 12)
    let utf8 = check("echo \"é\"; if true; do echo x; fi");
    assert_eq!(utf8.diagnostics.len(), 1);
    assert_eq!(utf8.diagnostics[0].span, Span::new(1, 12, 1, 23));

    // EOF without trailing newline
    let eof = check("if true; do");
    assert_eq!(eof.diagnostics.len(), 1);
    assert_eq!(eof.diagnostics[0].span, Span::new(1, 1, 1, 12));
}
