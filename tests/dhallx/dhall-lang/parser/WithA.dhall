-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithA.dhall | FileCheck %s

-- CHECK: {{[{] a = 1 [}] with a = 2}}
