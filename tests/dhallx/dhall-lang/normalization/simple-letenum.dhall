-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/letenumA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
