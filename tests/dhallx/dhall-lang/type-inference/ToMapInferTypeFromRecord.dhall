-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapInferTypeFromRecordA.dhall | FileCheck %s

-- CHECK: {{List [{] mapKey : Text, mapValue : forall x : Bool -> Bool [}]}}
