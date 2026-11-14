-- RUN: %dhall --check %lang/tests/type-inference/success/recordOfRecordOfTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<Private \| Public>}}
