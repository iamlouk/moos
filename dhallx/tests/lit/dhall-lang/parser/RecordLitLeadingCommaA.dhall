-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitLeadingCommaA.dhall | FileCheck %s

-- CHECK: {{[{] x = 0, y = 1 [}]}}
