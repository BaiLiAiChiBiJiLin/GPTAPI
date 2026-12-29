using System.Windows;
using System.Windows.Media;
using System.Windows.Controls;
using System.Windows.Markup;
namespace GptApi {
partial class Shell : Window {
    // Static WPF templates compiled into the desktop client. Never parse user markup.
    readonly ControlTemplate pickerStyle=(ControlTemplate)XamlReader.Parse(@"
    <ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='ComboBox'>
      <Grid>
        <ToggleButton x:Name='toggle' Focusable='False' ClickMode='Press' IsChecked='{Binding IsDropDownOpen, RelativeSource={RelativeSource TemplatedParent}, Mode=TwoWay}' Background='{TemplateBinding Background}' BorderBrush='{TemplateBinding BorderBrush}'>
          <ToggleButton.Template>
            <ControlTemplate TargetType='ToggleButton'>
              <Border x:Name='surface' Background='{TemplateBinding Background}' CornerRadius='9' BorderBrush='{TemplateBinding BorderBrush}' BorderThickness='1'/>
              <ControlTemplate.Triggers><Trigger Property='IsMouseOver' Value='True'><Setter TargetName='surface' Property='BorderBrush' Value='#87A1AE'/></Trigger></ControlTemplate.Triggers>
            </ControlTemplate>
          </ToggleButton.Template>
        </ToggleButton>
        <DockPanel IsHitTestVisible='False' Margin='10,6,10,6'>
          <Path DockPanel.Dock='Right' Data='M 0 0 L 4 4 8 0' Margin='10,1,0,0' Stroke='{TemplateBinding Foreground}' StrokeThickness='1.3' VerticalAlignment='Center'/>
          <ContentPresenter Content='{TemplateBinding SelectionBoxItem}' VerticalAlignment='Center'/>
        </DockPanel>
        <Popup x:Name='PART_Popup' IsOpen='{TemplateBinding IsDropDownOpen}' Placement='Bottom' AllowsTransparency='True' Focusable='False' PopupAnimation='Fade'>
          <Border Background='{TemplateBinding Background}' BorderBrush='{TemplateBinding BorderBrush}' BorderThickness='1' CornerRadius='10' MinWidth='{Binding ActualWidth,RelativeSource={RelativeSource TemplatedParent}}' MaxHeight='335' Padding='5' Margin='0,3'>
            <ScrollViewer VerticalScrollBarVisibility='Auto' CanContentScroll='True'><ItemsPresenter/></ScrollViewer>
          </Border>
        </Popup>
      </Grid>
    </ControlTemplate>");
    readonly ControlTemplate itemStyle=(ControlTemplate)XamlReader.Parse(@"
    <ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='ComboBoxItem'>
      <Border x:Name='back' Padding='11,7' Background='Transparent' CornerRadius='6'><ContentPresenter/></Border>
      <ControlTemplate.Triggers>
        <Trigger Property='IsSelected' Value='True'><Setter TargetName='back' Property='Background' Value='#2624BDA7'/></Trigger>
        <Trigger Property='IsHighlighted' Value='True'><Setter TargetName='back' Property='Background' Value='#4094B7C0'/></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>");
    readonly ControlTemplate depthStyle=(ControlTemplate)XamlReader.Parse(@"
    <ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='Slider'>
      <Grid Height='23' VerticalAlignment='Center'>
        <Border Background='{TemplateBinding Background}' CornerRadius='6' Height='8'/>
        <Track x:Name='PART_Track'>
          <Track.DecreaseRepeatButton><RepeatButton Opacity='0' Focusable='false' Command='Slider.DecreaseLarge'/></Track.DecreaseRepeatButton>
          <Track.Thumb><Thumb Width='16' Height='16' Cursor='Hand' Foreground='{TemplateBinding Foreground}'>
            <Thumb.Template><ControlTemplate TargetType='Thumb'><Ellipse Fill='White' Stroke='{TemplateBinding Foreground}' StrokeThickness='2'/></ControlTemplate></Thumb.Template>
          </Thumb></Track.Thumb>
          <Track.IncreaseRepeatButton><RepeatButton Opacity='0' Focusable='false' Command='Slider.IncreaseLarge'/></Track.IncreaseRepeatButton>
        </Track>
      </Grid>
    </ControlTemplate>");
    Color Hue(Brush brush){return ((SolidColorBrush)brush).Color;}
    Brush Surface(){
        var g=new LinearGradientBrush{StartPoint=new Point(0,0),EndPoint=new Point(1,1)};
        g.GradientStops.Add(new GradientStop(Hue(soft),-.1));g.GradientStops.Add(new GradientStop(Hue(bg),.34));
        g.GradientStops.Add(new GradientStop(Hue(bg),.68));g.GradientStops.Add(new GradientStop(Hue(soft),1.19));return g;
    }
}
}
