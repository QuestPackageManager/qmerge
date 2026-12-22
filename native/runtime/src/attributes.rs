//! Encodes custom attributes as il2cpp's `CustomAttributeDataReader.cpp` and
//! `BlobReader.cpp` read them.

use crate::Result;
use crate::builder::{Builder, IS_ENUM};
use crate::raw::{attrs, kind};
use merge_data::{AttributeValue as Value, CustomAttribute};
use serde_json::Number;

fn compressed(out: &mut Vec<u8>, value: u32) {
    match value {
        0..0x80 => out.push(value as u8),
        0x80..0x4000 => out.extend((value as u16 | 0x8000).to_be_bytes()),
        0x4000..0x2000_0000 => out.extend((value | 0xC000_0000).to_be_bytes()),
        0xFFFF_FFFE.. => out.push(value as u8),
        _ => {
            out.push(0xF0);
            out.extend(value.to_le_bytes());
        }
    }
}

/// The sign goes into the lowest bit.
fn compressed_signed(out: &mut Vec<u8>, value: i32) {
    let magnitude = if value < 0 { !value } else { value } as u32;
    compressed(out, magnitude << 1 | (value < 0) as u32);
}

/// Looks up the types that the values name.
pub trait Types {
    fn builder(&mut self) -> &mut Builder;
    fn resolve(&mut self, ty: usize) -> Result<i32>;
    fn name(&self, ty: usize) -> String;
}

/// How far a value is from the type it is passed as. The constructor with the
/// lowest sum is called.
type Distance = u32;
const SAME: Distance = 0;
const CONVERTED: Distance = 1;
const INTEGER_TO_FLOAT: Distance = 2;
const BOXED: Distance = 4;

/// `None`: the value does not fit the type.
type Fit = Result<Option<Distance>>;

pub struct Encoder<'a, T>(pub &'a mut T);

impl<T: Types> Encoder<'_, T> {
    fn builder(&mut self) -> &mut Builder {
        self.0.builder()
    }

    fn kind(&mut self, ty: i32) -> u8 {
        self.builder().ty(ty).kind()
    }

    fn system(&mut self, name: &str) -> i32 {
        let builder = self.builder();
        let class = builder.find_class("System", name).expect("a basic type");
        builder.definition(class).byval_type
    }

    fn is_system_type(&mut self, ty: i32) -> bool {
        let wanted = self.system("Type");
        self.builder().same(ty, wanted)
    }

    fn enum_class(&mut self, ty: i32) -> Option<i32> {
        if self.kind(ty) != kind::VALUETYPE {
            return None;
        }
        let class = self.builder().class_of(ty).ok()?;
        (self.builder().definition(class).bitfield & IS_ENUM != 0).then_some(class)
    }

    /// The kind of integer that an enum is stored as: its only instance field.
    fn stored_kind(&mut self, ty: i32) -> u8 {
        let Some(class) = self.enum_class(ty) else {
            return self.kind(ty);
        };
        let builder = self.builder();
        let definition = *builder.definition(class);
        (0..definition.field_count as i32)
            .map(|i| builder.metadata.fields[(definition.field_start + i) as usize].ty)
            .map(|field| *builder.ty(field))
            .find(|field| field.attrs() & attrs::FIELD_STATIC == 0)
            .map_or(kind::I4, |field| field.kind())
    }

    fn type_code(&mut self, out: &mut Vec<u8>, ty: i32) {
        if let Some(class) = self.enum_class(ty) {
            out.push(kind::ENUM);
            compressed_signed(out, self.builder().definition(class).byval_type);
        } else if self.is_system_type(ty) {
            out.push(kind::TYPE_INDEX);
        } else {
            out.push(self.kind(ty));
        }
    }

    /// A value, with its type code before it.
    fn typed(&mut self, out: &mut Vec<u8>, value: &Value, ty: i32) -> Fit {
        if self.kind(ty) != kind::OBJECT {
            self.type_code(out, ty);
            return self.value(out, value, ty);
        }
        let natural = match value {
            Value::Typed { ty, .. } => self.0.resolve(*ty)?,
            Value::TypeOf { .. } => self.system("Type"),
            Value::Null => {
                out.push(kind::OBJECT);
                return Ok(Some(BOXED));
            }
            Value::Bool(_) => self.system("Boolean"),
            Value::String(_) => self.system("String"),
            Value::Number(n) if n.is_f64() => self.system("Double"),
            Value::Number(n) => {
                let small = n.as_i64().is_some_and(|n| i32::try_from(n).is_ok());
                self.system(if small { "Int32" } else { "Int64" })
            }
            Value::Array(_) => {
                let object = self.system("Object");
                self.builder().array_of(object)
            }
        };
        if self.kind(natural) == kind::OBJECT {
            return Ok(None);
        }
        self.type_code(out, natural);
        Ok(self.value(out, value, natural)?.map(|d| d + BOXED))
    }

    /// A value whose type code has been written.
    fn value(&mut self, out: &mut Vec<u8>, value: &Value, ty: i32) -> Fit {
        if let Value::Typed { ty: given, value } = value {
            let given = self.0.resolve(*given)?;
            if !self.builder().same(given, ty) {
                return Ok(None);
            }
            // A type that was asked for is the right one
            return Ok(self.value(out, value, ty)?.map(|_| SAME));
        }
        if self.is_system_type(ty) {
            let index = match value {
                Value::Null => -1,
                Value::TypeOf { type_of } => self.0.resolve(*type_of)?,
                _ => return Ok(None),
            };
            compressed_signed(out, index);
            return Ok(Some(SAME));
        }
        let kind = self.kind(ty);
        Ok(match (kind, value) {
            (kind::STRING | kind::SZARRAY, Value::Null) => {
                compressed_signed(out, -1);
                Some(SAME)
            }
            (kind::STRING, Value::String(text)) => {
                compressed_signed(out, text.len() as i32);
                out.extend_from_slice(text.as_bytes());
                Some(SAME)
            }
            (kind::SZARRAY, Value::Array(elements)) => {
                let element = unsafe { self.builder().ty(ty).data.ty };
                let builder = self.builder();
                let known = builder.types.iter().rposition(|&t| t == element);
                let element = known.ok_or("an array of an unknown type")? as i32;
                let mixed = self.kind(element) == kind::OBJECT;
                compressed_signed(out, elements.len() as i32);
                self.type_code(out, element);
                // Whether each element has its own type code
                out.push(mixed as u8);
                let mut total = SAME;
                for value in elements {
                    let one = match mixed {
                        true => self.typed(out, value, element)?,
                        false => self.value(out, value, element)?,
                    };
                    let Some(one) = one else { return Ok(None) };
                    total += one;
                }
                Some(total)
            }
            (kind::BOOLEAN, Value::Bool(value)) => {
                out.push(*value as u8);
                Some(SAME)
            }
            (kind::R4 | kind::R8, Value::Number(n)) => {
                let Some(number) = n.as_f64() else {
                    return Ok(None);
                };
                if kind == kind::R4 {
                    out.extend((number as f32).to_le_bytes());
                } else {
                    out.extend(number.to_le_bytes());
                }
                Some(match (n.is_f64(), kind) {
                    (false, _) => INTEGER_TO_FLOAT,
                    (true, kind::R4) => CONVERTED,
                    (true, _) => SAME,
                })
            }
            (_, Value::Number(n)) => {
                let stored = self.stored_kind(ty);
                let fits = integer(out, n, stored);
                fits.then_some(if kind == kind::I4 { SAME } else { CONVERTED })
            }
            _ => None,
        })
    }

    /// Find the constructor for the arguments, and write those.
    fn constructor(&mut self, out: &mut Vec<u8>, class: i32, arguments: &[Value]) -> Result<i32> {
        let builder = self.builder();
        let candidates: Vec<(i32, Vec<i32>)> = builder
            .methods(class)
            .filter(|(_, m)| builder.metadata.string(m.name) == ".ctor")
            .filter(|(_, m)| m.parameter_count as usize == arguments.len())
            .map(|(i, m)| (i, builder.parameters(m).iter().map(|p| p.ty).collect()))
            .collect();
        let mut fitting = Vec::new();
        for (constructor, parameters) in candidates {
            let mut data = Vec::new();
            let mut total = Some(SAME);
            for (value, ty) in arguments.iter().zip(parameters) {
                let one = self.typed(&mut data, value, ty)?;
                total = total.zip(one).map(|(a, b)| a + b);
                if total.is_none() {
                    break;
                }
            }
            fitting.extend(total.map(|distance| (distance, constructor, data)));
        }
        fitting.sort_by_key(|&(distance, ..)| distance);
        match &fitting[..] {
            [] => Err(format!(
                "no constructor takes the {} given arguments",
                arguments.len()
            )),
            [(a, ..), (b, ..), ..] if a == b => Err("several constructors take the given \
                arguments: give the types of the values"
                .into()),
            [(_, constructor, data), ..] => {
                out.extend_from_slice(data);
                Ok(*constructor)
            }
        }
    }

    /// Write the value of a field or property, and which one it is. Returns
    /// whether it is a property.
    fn named(&mut self, out: &mut Vec<u8>, class: i32, name: &str, value: &Value) -> Result<bool> {
        let mut declaring = Some(class);
        while let Some(current) = declaring {
            let builder = self.builder();
            let metadata = &builder.metadata;
            let ty = *builder.definition(current);
            let property = (0..ty.property_count as i32).find_map(|i| {
                let property = &metadata.properties[(ty.property_start + i) as usize];
                if metadata.string(property.name) != name || property.set == -1 {
                    return None;
                }
                let setter = &metadata.methods[(ty.method_start + property.set) as usize];
                Some((i, builder.parameters(setter).last()?.ty, true))
            });
            let field = || {
                (0..ty.field_count as i32).find_map(|i| {
                    let field = &metadata.fields[(ty.field_start + i) as usize];
                    let is_static = builder.ty(field.ty).attrs() & attrs::FIELD_STATIC != 0;
                    (metadata.string(field.name) == name && !is_static)
                        .then_some((i, field.ty, false))
                })
            };
            if let Some((position, ty, is_property)) = property.or_else(field) {
                if self.typed(out, value, ty)?.is_none() {
                    return Err(format!("the value of {name} has the wrong type"));
                }
                if current == class {
                    compressed_signed(out, position);
                } else {
                    compressed_signed(out, -(position + 1));
                    compressed(out, current as u32);
                }
                return Ok(is_property);
            }
            declaring = builder.parent(current);
        }
        Err(format!("there is no field or settable property {name}"))
    }

    /// All attributes on one thing.
    pub fn encode(&mut self, attributes: &[CustomAttribute]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut data = Vec::new();
        compressed(&mut out, attributes.len() as u32);
        for attribute in attributes {
            let name = self.0.name(attribute.ty);
            let context = |e| format!("attribute {name}: {e}");
            let ty = self.0.resolve(attribute.ty)?;
            let class = self.builder().class_of(ty)?;
            let mut arguments = Vec::new();
            let constructor = self.constructor(&mut arguments, class, &attribute.arguments);
            out.extend(constructor.map_err(context)?.to_le_bytes());
            let (mut fields, mut properties) = ((0, Vec::new()), (0, Vec::new()));
            for (name, value) in &attribute.named {
                let mut member = Vec::new();
                let is_property = self.named(&mut member, class, name, value);
                let members = match is_property.map_err(context)? {
                    true => &mut properties,
                    false => &mut fields,
                };
                members.0 += 1;
                members.1.extend(member);
            }
            compressed(&mut data, attribute.arguments.len() as u32);
            compressed(&mut data, fields.0);
            compressed(&mut data, properties.0);
            for part in [arguments, fields.1, properties.1] {
                data.extend(part);
            }
        }
        out.extend(data);
        Ok(out)
    }
}

/// Returns whether the number fits.
fn integer(out: &mut Vec<u8>, number: &Number, kind: u8) -> bool {
    let Some(value) = number
        .as_i64()
        .map(i128::from)
        .or(number.as_u64().map(i128::from))
    else {
        return false;
    };
    macro_rules! write {
        ($ty:ty) => {
            <$ty>::try_from(value)
                .map(|v| out.extend(v.to_le_bytes()))
                .is_ok()
        };
    }
    match kind {
        kind::I1 => write!(i8),
        kind::U1 => write!(u8),
        kind::I2 => write!(i16),
        kind::U2 | kind::CHAR => write!(u16),
        kind::I4 => i32::try_from(value)
            .map(|v| compressed_signed(out, v))
            .is_ok(),
        kind::U4 => u32::try_from(value).map(|v| compressed(out, v)).is_ok(),
        kind::I8 => write!(i64),
        kind::U8 => write!(u64),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compresses_like_il2cpp() {
        let bytes = |v| {
            let mut out = Vec::new();
            compressed(&mut out, v);
            out
        };
        assert_eq!(bytes(0x7f), [0x7f]);
        assert_eq!(bytes(0x80), [0x80, 0x80]);
        assert_eq!(bytes(0x4000), [0xC0, 0, 0x40, 0]);
        assert_eq!(bytes(0x2000_0000), [0xF0, 0, 0, 0, 0x20]);
        assert_eq!(bytes(u32::MAX), [0xFF]);
        let signed = |v| {
            let mut out = Vec::new();
            compressed_signed(&mut out, v);
            out
        };
        assert_eq!(
            [signed(0), signed(-1), signed(3), signed(-3)],
            [[0], [1], [6], [5]]
        );
    }
}
