-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyBothCommasA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{]=[}]}}
