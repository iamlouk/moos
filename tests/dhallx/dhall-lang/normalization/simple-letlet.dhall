-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/letletA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1337}}
