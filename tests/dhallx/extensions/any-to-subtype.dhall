-- The payload type only needs to be a subtype of the target: { a : Natural }
-- is a subtype of { a : Natural, b : Text } (record width subtyping).
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Some { a = 1 }
Any/to { a : Natural, b : Text } (Any/from { a : Natural } { a = 1 })
