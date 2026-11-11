-- Union width subtyping: a narrow union literal is a subtype of the wide union
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: { a : <A : Natural | B : Natural> }
{ a = <A = 1> } : { a : <A : Natural | B : Natural> }
