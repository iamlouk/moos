-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/enumA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"Wizard"}}
