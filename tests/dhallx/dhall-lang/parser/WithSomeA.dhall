-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithSomeA.dhall | FileCheck %s

-- CHECK: {{[{] Some = 0 [}] with Some = 1}}
