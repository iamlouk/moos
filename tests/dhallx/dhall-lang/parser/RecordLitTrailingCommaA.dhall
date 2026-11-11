-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitTrailingCommaA.dhall | FileCheck %s

-- CHECK: {{[{] x = 0, y = 1 [}]}}
