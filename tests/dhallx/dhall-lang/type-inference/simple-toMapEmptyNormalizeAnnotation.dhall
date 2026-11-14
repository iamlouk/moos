-- RUN: %dhall --check %lang/tests/type-inference/success/simple/toMapEmptyNormalizeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List [{] mapKey : Text, mapValue : Double [}]}}
