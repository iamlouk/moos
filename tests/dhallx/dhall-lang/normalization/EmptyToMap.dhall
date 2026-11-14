-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/EmptyToMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\] : List [{] mapKey : Text, mapValue : Natural [}]}}
