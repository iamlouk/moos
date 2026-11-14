-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOnOptionalNoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{None Natural}}
