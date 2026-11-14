-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitNixLikeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = 1, z = True [}] [}]}}
