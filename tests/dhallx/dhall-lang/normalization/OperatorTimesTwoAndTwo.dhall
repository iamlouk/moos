-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesTwoAndTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{4}}
