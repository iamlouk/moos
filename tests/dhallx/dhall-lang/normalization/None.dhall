-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{None}}
