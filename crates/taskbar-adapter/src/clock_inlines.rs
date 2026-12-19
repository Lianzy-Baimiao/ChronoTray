//! InlineCollection is an IVector<Windows.UI.Xaml.Documents.Inline>.
use crate::{
    clock::font_family,
    clock_style::brush,
    property::{Property, property},
    xaml::{Object, StringHandle, check},
    xaml_abi::*,
};
use windows_collections::IVector;
use windows_core::{Interface, RuntimeType, imp::ConstBuffer};

#[repr(transparent)]
#[derive(Clone)]
pub(crate) struct Inline(windows_core::IUnknown);
unsafe impl Interface for Inline {
    type Vtable = IInline_Vtbl;
    const IID: windows_core::GUID = windows_core::GUID::from_values(
        IID_IInline.data1,
        IID_IInline.data2,
        IID_IInline.data3,
        IID_IInline.data4,
    );
}
impl RuntimeType for Inline {
    const SIGNATURE: ConstBuffer = ConstBuffer::from_slice(b"rc(Windows.UI.Xaml.Documents.Inline;")
        .push_other(ConstBuffer::for_interface::<Self>())
        .push_slice(b")");
}

pub(crate) fn collection(node: &Object) -> Result<IVector<Inline>, String> {
    let block = node.query(&IID_ITextBlock)?;
    let items = unsafe { property(&block, block.table::<ITextBlock_Vtbl>().Inlines)? };
    cast(&items)
}

fn cast<T: Interface>(object: &Object) -> Result<T, String> {
    let raw = object.raw();
    unsafe { windows_core::IUnknown::from_raw_borrowed(&raw) }
        .ok_or("缺少时钟文字对象")?
        .cast()
        .map_err(|e| e.to_string())
}

struct Run {
    text: Object,
    inline: Inline,
}
impl Run {
    fn new((size, family): (f64, &str), color: Option<&str>) -> Result<Self, String> {
        let text = crate::preview::activate("Windows.UI.Xaml.Documents.Run")?.query(&IID_IRun)?;
        let element = text.query(&IID_ITextElement)?;
        let font = font_family(family)?.query(&IID_IFontFamily)?;
        unsafe {
            let table = element.table::<ITextElement_Vtbl>();
            check((table.SetFontSize)(element.raw(), size), "Run.FontSize")?;
            check(
                (table.SetFontFamily)(element.raw(), font.raw()),
                "Run.FontFamily",
            )?;
            if let Some(color) = color {
                let foreground = brush(color)?.query(&IID_IBrush)?;
                check(
                    (table.SetForeground)(element.raw(), foreground.raw()),
                    "Run.Foreground",
                )?;
            }
        }
        let inline = cast(&text)?;
        Ok(Self { text, inline })
    }

    fn set_text(&self, value: &str) -> Result<(), String> {
        let value = StringHandle::new(value)?;
        unsafe {
            check(
                (self.text.table::<IRun_Vtbl>().SetText)(self.text.raw(), value.0),
                "Run.Text",
            )
        }
    }
}

/// Reuse styled runs between ticks. Setting Text detaches the old inlines,
/// including when Shell writes the next native time during a refresh.
pub(crate) struct Rows([Run; 2]);
impl Rows {
    pub(crate) fn new(fonts: [(f64, &str); 2], colors: [Option<&str>; 2]) -> Result<Self, String> {
        Ok(Self([
            Run::new(fonts[0], colors[0])?,
            Run::new(fonts[1], colors[1])?,
        ]))
    }

    pub(crate) fn write(
        &self,
        snapshot: &Property,
        text: &str,
        split: usize,
    ) -> Result<(), String> {
        let (top, bottom) = text.split_at_checked(split).ok_or("时钟分行位置无效")?;
        let mut runs = Vec::with_capacity(2);
        for (run, value) in self.0.iter().zip([top, bottom]) {
            if !value.is_empty() {
                run.set_text(value)?;
                runs.push(Some(run.inline.clone()));
            }
        }
        if !runs.is_empty() {
            collection(snapshot.target())?
                .ReplaceAll(&runs)
                .map_err(|e| format!("时钟分行样式写入失败：{e}"))?;
            if !snapshot.owns_current()? {
                return Err("时钟分行样式与原文本不一致".into());
            }
        }
        Ok(())
    }
}
