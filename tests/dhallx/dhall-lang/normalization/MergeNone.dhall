-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeNoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{False}}
