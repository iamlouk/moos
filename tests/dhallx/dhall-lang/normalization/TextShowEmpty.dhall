-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{""""}}
