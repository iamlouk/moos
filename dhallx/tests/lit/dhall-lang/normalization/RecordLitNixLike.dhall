-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitNixLikeA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = 1, z = True [}] [}]}}
