using System;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Markup;
using System.Windows.Automation;

namespace GptApi {
partial class Shell : Window {
    // Small monoline icons have a fixed view box and inherit the active palette.
    FrameworkElement Symbol(string key, double size=17, Brush color=null){
        string path;
        switch(key){
            case "new": path="M14 4 H6 Q3 4 3 7 V18 Q3 21 6 21 H17 Q20 21 20 18 V11 M9 15 L10 11 18 3 Q20 1 22 4 L13 14 Z";break;
            case "plugin": path="M13 4 H19 Q20 4 20 5 V10 C24 8 24 16 20 14 V20 H14 C16 16 8 16 10 20 H4 V14 C8 16 8 8 4 10 V4 H10 C8 0 15 0 13 4 Z";break;
            case "clock":path="M21 12 A9 9 0 1 1 3 12 A9 9 0 1 1 21 12 M12 7 V12 L16 14";break;
            case "laptop":path="M4 16 V6 Q4 4 6 4 H18 Q20 4 20 6 V16 M2 17 H22 L21 20 H3 Z";break;
            case "folder":path="M3 9 V6 Q3 4 5 4 H10 L13 7 H19 Q21 7 21 9 V10 M3 10 H22 L20 19 Q20 20 18 20 H5 Q3 20 3 18 Z";break;
            case "folder-add":path="M11 20 H5 Q3 20 3 18 V6 Q3 4 5 4 H10 L13 7 H19 Q21 7 21 9 V12 M3 10 H21 M17 14 V22 M13 18 H21";break;
            case "close":path="M6 6 L18 18 M6 18 L18 6";break;
            case "search":path="M17 10.5 A6.8 6.8 0 1 1 3.4 10.5 A6.8 6.8 0 1 1 17 10.5 M15.5 15.5 L21 21";break;
            case "rail":path="M5 4 H19 Q21 4 21 6 V18 Q21 20 19 20 H5 Q3 20 3 18 V6 Q3 4 5 4 M9 4 V20";break;
            case "send":path="M12 20 V4 M5 11 L12 4 19 11";break;
            case "stop":path="M6 6 H18 V18 H6 Z";break;
            case "active":path="M4 12 L9 17 20 6";break;
            case "down":path="M5 9 L12 16 19 9";break;
            case "right":path="M9 5 L16 12 9 19";break;
            case "plus":path="M4 12 H20 M12 4 V20";break;
            case "shield":path="M12 2 Q16 5 20 5 V11 Q20 18 12 22 Q4 18 4 11 V5 Q8 5 12 2 M8 12 L11 15 16 9";break;
            case "paperclip":path="M8 13 L16 5 Q19 2 21 5 Q23 7 20 10 L10 20 Q6 24 3 20 Q0 17 4 13 L15 2 M16 9 L9 16 Q7 18 6 16 Q5 15 7 13";break;
            case "globe":path="M21 12 A9 9 0 1 1 3 12 A9 9 0 1 1 21 12 M3 12 H21 M12 3 C6 7 6 17 12 21 C18 17 18 7 12 3";break;
            case "picture":path="M5 3 H19 Q21 3 21 5 V19 Q21 21 19 21 H5 Q3 21 3 19 V5 Q3 3 5 3 M3 17 L9 11 13 15 16 12 21 17 M16 7 A1.3 1.3 0 1 1 13.4 7 A1.3 1.3 0 1 1 16 7";break;
            case "updates":path="M4 10 A8 8 0 0 1 19 8 L20 9 M20 4 V9 H15 M20 14 A8 8 0 0 1 5 16 L4 15 M4 20 V15 H9";break;
            case "member":path="M14 8 A4 4 0 1 1 6 8 A4 4 0 1 1 14 8 M3 20 Q3 14 10 14 Q17 14 17 20 M17 4 Q22 8 17 12 M19 15 Q22 16 22 20";break;
            case "usage":path="M4 3 V20 H21 M9 16 V10 M14 16 V5 M19 16 V8";break;
            case "theme":path="M12 3 C2 3 -1 16 8 20 Q16 23 14 17 Q13 14 17 14 Q22 15 21 10 Q20 3 12 3 M7 11 h.5 M10 7 h.5 M15 7 h.5";break;
            case "logout":path="M11 4 H5 Q3 4 3 6 V18 Q3 20 5 20 H11 M10 12 H22 M17 7 L22 12 17 17";break;
            case "git":path="M9 5 A2.5 2.5 0 1 1 4 5 A2.5 2.5 0 1 1 9 5 M9 19 A2.5 2.5 0 1 1 4 19 A2.5 2.5 0 1 1 9 19 M20 6 A2.5 2.5 0 1 1 15 6 A2.5 2.5 0 1 1 20 6 M6.5 7.5 V16.5 M17.5 8.5 Q18 13 12 13 Q6.5 13 6.5 16";break;
            case "gear":path="M12 9 A3 3 0 1 1 11.99 9 M10 3 L14 3 15 5.5 18 6 20.5 9 19.5 12 20.5 15 18 18 15 18.5 14 21 10 21 9 18.5 6 18 3.5 15 4.5 12 3.5 9 6 6 9 5.5 Z";break;
            default:path="M5 12 h.4 M12 12 h.4 M19 12 h.4";break;
        }
        var canvas=new Grid{Width=24,Height=24};
        var shape=new System.Windows.Shapes.Path{Data=Geometry.Parse(path),Stroke=color??ink,
            StrokeThickness=(key=="send"||key=="more")?2.4:1.7,StrokeLineJoin=PenLineJoin.Round,StrokeStartLineCap=PenLineCap.Round,StrokeEndLineCap=PenLineCap.Round};
        if(key=="stop")shape.Fill=color??ink;
        canvas.Children.Add(shape);
        return new Viewbox{Width=size,Height=size,Child=canvas,VerticalAlignment=VerticalAlignment.Center,IsHitTestVisible=false};
    }
    readonly ControlTemplate quietStyle=(ControlTemplate)XamlReader.Parse(@"
        <ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='Button'>
          <Border Padding='{TemplateBinding Padding}' Background='{TemplateBinding Background}' CornerRadius='9'>
            <Grid><ContentPresenter VerticalAlignment='Center' HorizontalAlignment='{TemplateBinding HorizontalContentAlignment}'/></Grid>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='#18829599'/></Trigger>
            <Trigger Property='IsPressed' Value='True'><Setter Property='Opacity' Value='.62'/></Trigger>
            <Trigger Property='IsEnabled' Value='False'><Setter Property='Opacity' Value='.55'/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>");
    TextBlock Caption(string value,double size=13,Brush brush=null,bool bold=false){
        var label=Txt(value,size,bold);label.Foreground=brush??ink;label.TextWrapping=TextWrapping.NoWrap;
        label.TextTrimming=TextTrimming.CharacterEllipsis;label.Margin=new Thickness(0);return label;
    }
    Button Quiet(string name,Action execute,object contents=null){
        var b=Btn("",execute);b.Template=quietStyle;b.Background=Brushes.Transparent;
        b.Padding=new Thickness(8,5,8,5);b.Margin=new Thickness(0);b.MinHeight=30;b.Content=contents??Caption(name);
        AutomationProperties.SetName(b,name);return b;
    }
    Button Tiny(string key,string name,Action execute,double size=17){
        var b=Quiet(name,execute,Symbol(key,size,muted));b.ToolTip=name;
        b.Padding=new Thickness(5);b.Width=b.Height=30;return b;
    }
    Button ItemButton(string icon,string name,Action execute,bool selected=false){
        var p=new DockPanel();if(icon!=""){
            var glyph=Symbol(icon,17);glyph.Margin=new Thickness(0,0,10,0);DockIt(p,glyph,Dock.Left);
        }
        if(selected)DockIt(p,Symbol("active",14,accent),Dock.Right);
        p.Children.Add(Caption(name,13.5));
        var b=Quiet(name,execute,p);b.HorizontalContentAlignment=HorizontalAlignment.Stretch;
        b.Padding=new Thickness(10,7,10,7);b.MinHeight=35;
        if(selected)b.Background=soft;
        return b;
    }
    Popup activeMenu;
    void CloseMenu(){
        var old=activeMenu;activeMenu=null;if(old!=null)old.IsOpen=false;
    }
    void Flyout(Button anchor,FrameworkElement content,bool right=false){
        CloseMenu();
        var inner=Card(content,paper,7,15);
        inner.Effect=new DropShadowEffect{BlurRadius=17,Opacity=.16,ShadowDepth=3,Direction=270};
        inner.Margin=new Thickness(12,11,12,12);
        var menu=new Popup{PlacementTarget=anchor,Placement=PlacementMode.Top,StaysOpen=false,AllowsTransparency=true,Child=inner,PopupAnimation=PopupAnimation.Fade};
        inner.Measure(new Size(double.PositiveInfinity,double.PositiveInfinity));
        menu.HorizontalOffset=right?anchor.ActualWidth-inner.DesiredSize.Width+12:-12;menu.VerticalOffset=5;
        inner.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Escape){CloseMenu();anchor.Focus();e.Handled=true;}};
        menu.Closed+=(s,e)=>{if(activeMenu==menu)activeMenu=null;};
        activeMenu=menu;menu.IsOpen=true;
    }
    StackPanel MenuStack(double width=220){return new StackPanel{Width=width,Background=paper};}
    void MenuAction(StackPanel items,string icon,string title,Action action,bool selected=false){
        items.Children.Add(ItemButton(icon,title,()=>{CloseMenu();action();},selected));
    }
    void Divider(StackPanel items){
        items.Children.Add(new Border{Height=1,Background=edge,Margin=new Thickness(7,5,7,5)});
    }
    void ThemeMenu(Button anchor){
        var p=MenuStack(186);
        for(int i=0;i<ThemeNames.Length;i++){
            int id=i;
            var button=ItemButton("",ThemeNames[i],()=>{CloseMenu();Palette(id);System.IO.Directory.CreateDirectory(LocalRoot);System.IO.File.WriteAllText(System.IO.Path.Combine(LocalRoot,"theme.txt"),id.ToString());BuildWorkspace();},theme==i);
            var dot=new Border{Background=Hex(ColorsByTheme[i][5]),CornerRadius=new CornerRadius(7),Height=14,Width=14,Margin=new Thickness(0,0,10,0)};
            var d=(DockPanel)button.Content;DockPanel.SetDock(dot,Dock.Left);d.Children.Insert(0,dot);p.Children.Add(button);
        }
        Flyout(anchor,p);
    }
    void AccountMenu(Button anchor){
        var p=MenuStack(224);
        if(!PersonalMode){
            bool admin=S(UserData,"role")=="admin";
            if(admin)MenuAction(p,"member","成员与权限",ShowAdmin);
            MenuAction(p,"usage",admin?"用量与成本":"我的用量",ShowUsage);
        }
        if(PersonalMode)MenuAction(p,"usage","本次用量",()=>Warn(PersonalUsageText()));
        MenuAction(p,"gear","本机数据与设置",LocalSettings);
        MenuAction(p,"theme","主题 · "+ThemeNames[theme],()=>ThemeMenu(anchor));
        MenuAction(p,"updates",updateVersion==""?"检查更新 · "+Build.Version:"发现新版 · "+updateVersion,ShowUpdates);
        Divider(p);MenuAction(p,"logout",PersonalMode?"断开个人 Key":"退出登录",SignOut);
        Flyout(anchor,p);
    }
}
}
