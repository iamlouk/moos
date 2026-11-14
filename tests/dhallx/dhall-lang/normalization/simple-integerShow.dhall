-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/integerShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = "\+1337", example1 = "-42", example2 = "\+0" [}]}}
