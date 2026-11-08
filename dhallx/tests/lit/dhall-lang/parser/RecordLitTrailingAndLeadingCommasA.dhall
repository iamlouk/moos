-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitTrailingAndLeadingCommasA.dhall | FileCheck %s

-- CHECK: {{[{] x = 0, y = 1 [}]}}
