-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithMultipleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a\.b = 1, c\.d = 2 [}] with a\.b = 3 with c\.e = 4}}
