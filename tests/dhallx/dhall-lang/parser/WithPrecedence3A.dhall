-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithPrecedence3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(foo\.default // [{] x = 0 [}] : foo\.Type\) with x = 1}}
