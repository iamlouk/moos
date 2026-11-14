-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/doubleShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = "-0\.42", example1 = "13\.37", example2 = "NaN", example3 = "Infinity", example4 = "-Infinity" [}]}}
