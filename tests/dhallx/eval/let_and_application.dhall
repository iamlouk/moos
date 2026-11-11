-- RUN: %dhall %s | FileCheck %s

let f = \(x : Natural) -> x * 2 in let y = f 21 in { result = y }
-- CHECK: result: 42
