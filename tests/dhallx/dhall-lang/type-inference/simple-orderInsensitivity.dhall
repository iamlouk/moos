-- RUN: %dhall --check %lang/tests/type-inference/success/simple/orderInsensitivityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(f : [{] bar : Text, foo : Text [}] -> Bool\) -> Bool}}
