-- RUN: %dhall --parse %lang/tests/parser/success/annotationsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(\[\] : List List Natural ⫽ \[1, 2, 3\] ⫽ \(\[1, 2, 3\] : List Natural\) : List Natural\)}}
