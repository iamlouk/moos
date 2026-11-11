-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyBothCommasA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
