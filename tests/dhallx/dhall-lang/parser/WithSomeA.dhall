-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] Some = 0 [}] with Some = 1}}
