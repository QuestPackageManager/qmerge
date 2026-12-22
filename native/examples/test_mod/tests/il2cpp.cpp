// Stands in for il2cpp. runs.rs sets what the functions do; only throwing and
// catching has to be C++.
#include <cstddef>

using Any = long (*)(long, long, long, long);

#define FORWARD(name)                                       \
    extern "C" {                                            \
    Any name##_impl;                                        \
    long il2cpp_##name(long a, long b, long c, long d) {    \
        return name##_impl(a, b, c, d);                     \
    }                                                       \
    }

FORWARD(domain_get)
FORWARD(domain_get_assemblies)
FORWARD(assembly_get_image)
FORWARD(get_corlib)
FORWARD(class_from_name)
FORWARD(class_from_il2cpp_type)
FORWARD(class_is_assignable_from)
FORWARD(class_is_valuetype)
FORWARD(class_get_method_from_name)
FORWARD(object_new)
FORWARD(runtime_class_init)
FORWARD(gc_wbarrier_set_field)
FORWARD(exception_from_name_msg)

struct Wrapper { void* exception; };

extern "C" {
void* (*invoke_impl)(const void*, void*, void**);

[[noreturn]] void il2cpp_raise_exception(void* exception) { throw Wrapper{exception}; }

void* il2cpp_runtime_invoke(const void* method, void* object, void** arguments, void** exception) {
    try {
        return invoke_impl(method, object, arguments);
    } catch (Wrapper& thrown) {
        *exception = thrown.exception;
        return nullptr;
    }
}
}
