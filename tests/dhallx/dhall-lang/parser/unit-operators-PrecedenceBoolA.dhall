-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/PrecedenceBoolA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{a && b \|\| c d == e \|\| f != g && h \|\| i}}
