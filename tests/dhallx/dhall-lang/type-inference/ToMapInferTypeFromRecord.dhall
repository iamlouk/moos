-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapInferTypeFromRecordA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List [{] mapKey : Text, mapValue : forall \(x : Bool\) -> Bool [}]}}
