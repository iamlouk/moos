-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitSomeA.dhall | FileCheck %s

-- CHECK: {{[{] Some = 0 [}]}}
