-- RUN: %dhall --parse %lang/tests/parser/success/listA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\[\+1, \+2, \+3\], \(\[\+1, \+2, \+3\] : List Integer\), \[\] : List Integer\]}}
