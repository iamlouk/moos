-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunSomeA.dhall | FileCheck %s

-- CHECK: {{[{] Some = Some [}]}}
