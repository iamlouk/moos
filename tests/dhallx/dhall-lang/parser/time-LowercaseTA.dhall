-- RUN: %dhall --parse %lang/tests/parser/success/time/LowercaseTA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(2000-01-01 t12 : \(0 : 0\)\)}}
