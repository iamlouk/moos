-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/EmptyToMapA.dhall | FileCheck %s

-- CHECK: {{\[\] : List [{] mapKey : Text, mapValue : Natural [}]}}
